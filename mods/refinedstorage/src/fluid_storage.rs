//! Fluid resources are not item stacks. Store exact IDs and components,
//! measured in mB (one Fabric bucket = 1000 mB after native conversion).
use crate::{
    Runtime, Stack, blocks, decorated,
    disk::{Disk, Drive, Tier},
    grid_preferences,
    grid_search::{
        self,
        catalogue::{self, Layout, Page, Target},
    },
    network::{Network, Role},
    player_storage,
    security_manager::{self, Permission},
    settings::Compound,
    stack::{Direction, Sort},
    storage_policy,
    transfer::{self, Endpoint, External},
};
use fastnbt::Value;
use moddedmc_api::{
    Player, Pos,
    containers::{
        self, CatalogueView, ItemSnapshotCell, LinkedCatalogueFluidProvider, LinkedFluidContainer,
        LinkedFluidProvider,
    },
    content::{EntitySnapshot, World},
    entities::Entity,
    fluid_world::LiveFluidQuote,
    interaction::UseBlock,
    inventory_menu::{Action, GhostClick, GhostClickKind},
    multi_entity_cas::Participant,
    player_transactions::{self, SlotEdit, StackEdit},
    services::{fluid_handlers, item_fluid},
};
use std::{borrow::Cow, cmp::Reverse};

mod charged_bucket;
pub(crate) mod combined_banks;
pub(crate) use charged_bucket::can_open as charged_receiver_available;

pub const BUCKET: u64 = 1000;
const MAX_TYPES: usize = 1024;

#[derive(Clone, Debug, PartialEq)]
pub struct Resource {
    pub id: String,
    pub components: Compound,
}
impl Resource {
    pub fn vanilla(id: &str) -> Self {
        Self {
            id: id.into(),
            components: Compound::new(),
        }
    }
    fn plain_bucket_fluid(&self) -> bool {
        self.components.is_empty()
            && matches!(self.id.as_str(), "minecraft:water" | "minecraft:lava")
    }

    pub(crate) fn name(&self, api: Runtime) -> String {
        let Some((namespace, path)) = self.id.split_once(':') else {
            return self.id.clone();
        };
        // Validated resource IDs contain no JSON delimiters. Vanilla fluids use
        // their block's translation, registered variants use the fluid key.
        let kind = if namespace == "minecraft" {
            "block"
        } else {
            "fluid"
        };
        let key = format!("{kind}.{namespace}.{path}");
        api.localization
            .resolve(&format!(r#"{{"translate":"{key}"}}"#))
            .filter(|text| text != &key)
            .unwrap_or_else(|| path.replace('_', " "))
    }

    pub(crate) fn valid(&self) -> bool {
        let Some((namespace, path)) = self.id.split_once(':') else {
            return false;
        };
        !namespace.is_empty()
            && !path.is_empty()
            && self.id != "minecraft:empty"
            && namespace
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"_.-".contains(&b))
            && path
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"_.-/".contains(&b))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Record {
    pub resource: Resource,
    pub amount: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Tracked {
    pub resource: Resource,
    pub time: u64,
    pub actor: String,
}

pub fn track(disk: &mut Disk, resource: &Resource, actor: &str, time: u64) {
    if !disk.tier.fluid()
        || !resource.valid()
        || actor.is_empty()
        || actor.len() > 256
        || time > i64::MAX as u64
    {
        return;
    }
    let history = &mut disk.fluid_tracked;
    if let Some(existing) = history.iter_mut().find(|entry| entry.resource == *resource) {
        existing.actor = actor.into();
        existing.time = time;
        return;
    }
    if history.len() == MAX_TYPES
        && let Some((index, _)) = history.iter().enumerate().min_by_key(|(_, e)| e.time)
    {
        history.remove(index);
    }
    history.push(Tracked {
        resource: resource.clone(),
        time,
        actor: actor.into(),
    });
}

pub fn encode_history(history: &[Tracked], mut budget: usize) -> Value {
    let mut newest: Vec<_> = history.iter().collect();
    newest.sort_by_key(|entry| std::cmp::Reverse(entry.time));
    Value::List(
        newest
            .into_iter()
            .filter_map(|entry| {
                let fields = Compound::from([
                    ("id".into(), Value::String(entry.resource.id.clone())),
                    (
                        "components".into(),
                        Value::Compound(entry.resource.components.clone()),
                    ),
                    ("actor".into(), Value::String(entry.actor.clone())),
                    ("time".into(), Value::Long(i64::try_from(entry.time).ok()?)),
                ]);
                let size = fastnbt::to_bytes(&fields).ok()?.len();
                if size > budget {
                    return None;
                }
                budget -= size;
                Some(Value::Compound(fields))
            })
            .collect(),
    )
}

pub fn decode_history(value: &Value) -> Option<Vec<Tracked>> {
    let Value::List(entries) = value else {
        return None;
    };
    if entries.len() > MAX_TYPES {
        return None;
    }
    let mut history: Vec<Tracked> = Vec::new();
    for entry in entries {
        let Value::Compound(fields) = entry else {
            return None;
        };
        let (
            Some(Value::String(id)),
            Some(Value::Compound(components)),
            Some(Value::String(actor)),
            Some(Value::Long(time)),
        ) = (
            fields.get("id"),
            fields.get("components"),
            fields.get("actor"),
            fields.get("time"),
        )
        else {
            return None;
        };
        let resource = Resource {
            id: id.clone(),
            components: components.clone(),
        };
        if !resource.valid()
            || actor.is_empty()
            || actor.len() > 256
            || history.iter().any(|entry| entry.resource == resource)
        {
            return None;
        }
        history.push(Tracked {
            resource,
            time: u64::try_from(*time).ok()?,
            actor: actor.clone(),
        });
    }
    Some(history)
}

pub fn valid_records(records: &[Record], capacity: u64) -> bool {
    records.len() <= MAX_TYPES
        && records.iter().enumerate().all(|(i, record)| {
            record.amount > 0
                && record.amount <= i64::MAX as u64
                && record.resource.valid()
                && !records[..i]
                    .iter()
                    .any(|previous| previous.resource == record.resource)
        })
        && records
            .iter()
            .try_fold(0u64, |sum, entry| sum.checked_add(entry.amount))
            .is_some_and(|sum| sum <= capacity)
}

pub fn encode_records(records: &[Record]) -> Value {
    Value::List(
        records
            .iter()
            .map(|entry| {
                let mut fields = Compound::from([
                    ("id".into(), Value::String(entry.resource.id.clone())),
                    ("amount".into(), Value::Long(entry.amount as i64)),
                ]);
                if !entry.resource.components.is_empty() {
                    fields.insert(
                        "components".into(),
                        Value::Compound(entry.resource.components.clone()),
                    );
                }
                Value::Compound(fields)
            })
            .collect(),
    )
}

pub fn decode_records(value: &Value) -> Option<Vec<Record>> {
    let Value::List(entries) = value else {
        return None;
    };
    if entries.len() > MAX_TYPES {
        return None;
    }
    let records: Vec<_> = entries
        .iter()
        .map(|value| {
            let Value::Compound(fields) = value else {
                return None;
            };
            let (Some(Value::String(id)), Some(Value::Long(amount))) =
                (fields.get("id"), fields.get("amount"))
            else {
                return None;
            };
            let components = match fields.get("components") {
                None => Compound::new(),
                Some(Value::Compound(components)) => components.clone(),
                _ => return None,
            };
            Some(Record {
                resource: Resource {
                    id: id.clone(),
                    components,
                },
                amount: u64::try_from(*amount).ok()?,
            })
        })
        .collect::<Option<_>>()?;
    valid_records(&records, u64::MAX).then_some(records)
}

pub fn change_disk(disk: &mut Disk, resource: &Resource, amount: u64, insert: bool) -> u64 {
    if !disk.tier.fluid() || !resource.valid() || amount == 0 {
        return 0;
    }
    let index = disk
        .fluids
        .iter()
        .position(|entry| &entry.resource == resource);
    if insert {
        let accepted = amount.min(disk.remaining());
        if let Some(index) = index {
            let entry = &mut disk.fluids[index];
            let accepted = accepted.min((i64::MAX as u64).saturating_sub(entry.amount));
            entry.amount += accepted;
            accepted
        } else if accepted > 0 && disk.fluids.len() < MAX_TYPES {
            let accepted = accepted.min(i64::MAX as u64);
            disk.fluids.push(Record {
                resource: resource.clone(),
                amount: accepted,
            });
            accepted
        } else {
            0
        }
    } else {
        let Some(index) = index else {
            return 0;
        };
        let accepted = amount.min(disk.fluids[index].amount);
        disk.fluids[index].amount -= accepted;
        if disk.fluids[index].amount == 0 {
            disk.fluids.remove(index);
        }
        accepted
    }
}

pub fn change_drive(
    drive: &mut Drive,
    resource: &Resource,
    amount: u64,
    insert: bool,
    actor: Option<(&str, u64)>,
) -> u64 {
    let mut moved = 0;
    for disk in drive.disks.iter_mut().flatten() {
        let accepted = change_disk(disk, resource, amount - moved, insert);
        if accepted > 0
            && let Some((name, time)) = actor
        {
            track(disk, resource, name, time);
        }
        moved += accepted;
        if moved == amount {
            break;
        }
    }
    moved
}

pub const OPEN: u64 = 1900;
const BACK: u64 = 1901;
const EXTRACT: u64 = 1910;

pub fn bucket_item(resource: &Resource) -> Option<Cow<'static, str>> {
    if !resource.components.is_empty() {
        return None;
    }
    match resource.id.as_str() {
        "minecraft:water" => Some(Cow::Borrowed("minecraft:water_bucket")),
        "minecraft:lava" => Some(Cow::Borrowed("minecraft:lava_bucket")),
        id => moddedmc_api::fluid_world::require_registration()
            .ok()?
            .by_fluid(id)
            .filter(|pair| pair.source == id && !pair.bucket.is_empty())
            .map(|pair| Cow::Owned(pair.bucket)),
    }
}

pub(crate) fn from_bucket(item: &Stack) -> Option<Resource> {
    if item.count != 1 {
        return None;
    }
    let vanilla = match item.id.as_str() {
        "minecraft:water_bucket" => "minecraft:water",
        "minecraft:lava_bucket" => "minecraft:lava",
        id => {
            let pair = moddedmc_api::fluid_world::require_registration()
                .ok()?
                .by_bucket(id)?;
            return Some(Resource::vanilla(&pair.source));
        }
    };
    item.same_item(&Stack::of(&item.id)?)
        .then(|| Resource::vanilla(vanilla))
}

pub(crate) struct BucketCell {
    pub site: Pos,
    pub before: EntitySnapshot,
    pub replacement: Vec<u8>,
}

#[derive(Default)]
struct BucketQuote {
    accepted: u32,
    retained: u32,
    cells: Vec<BucketCell>,
    physical: PhysicalMeasure,
}

#[derive(Clone, Copy, Default)]
enum PhysicalMeasure {
    #[default]
    None,
    One(Endpoint, u32),
    Several,
}

impl PhysicalMeasure {
    fn record(&mut self, endpoint: Endpoint, amount: u32) {
        *self = if matches!(self, Self::None) {
            Self::One(endpoint, amount)
        } else {
            Self::Several
        };
    }
}

#[derive(Clone, Copy)]
enum PhysicalBucketProvider {
    Monitor,
    MonitorRegistered,
    LegacyCatalogue,
    LinkedRegistered,
    None,
}

struct RegisteredBucketPayer {
    endpoint: Endpoint,
    before: EntitySnapshot,
    slot: u32,
    joint: bool,
}

enum NetworkBucketPayment {
    Cells,
    Registered(RegisteredBucketPayer),
    Native {
        endpoint: Endpoint,
        state: u32,
        slot: u32,
        expected: Vec<u8>,
    },
}

pub(crate) struct BucketTargets {
    digital: Vec<storage_policy::Target>,
    external: Vec<(Endpoint, External)>,
}

struct LinkedBankQuote {
    cells: Vec<BucketCell>,
    tank: Option<LinkedTank>,
}

struct LinkedTank {
    endpoint: Endpoint,
    before: EntitySnapshot,
    amount: u32,
    station: BucketCell,
}

impl BucketTargets {
    fn linked_catalogue(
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

    fn prepare_linked(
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
    fn pay_empty_bucket(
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
                            | PhysicalBucketProvider::LinkedRegistered
                    )
                    .then(|| world.entity_snapshot(endpoint.pos))
                    .flatten();
                    if let Some(before) = registered {
                        if !api
                            .containers
                            .has_handler(world, endpoint.pos, endpoint.face)
                        {
                            continue;
                        }
                        // A signal outside this cohort cannot be fenced by the saved image.
                        if policy.redstone != storage_policy::Redstone::Ignore {
                            return None;
                        }
                        let quote = if matches!(physical, PhysicalBucketProvider::MonitorRegistered)
                        {
                            crate::fluid_processing::monitor_bucket_quote(
                                world, endpoint, before, item,
                            )
                        } else {
                            crate::fluid_processing::linked_bucket_quote(api, world, endpoint)
                        };
                        let crate::fluid_processing::LinkedBucketQuote::Slot { before, slot } =
                            quote?
                        else {
                            continue;
                        };
                        let guard = external_bucket_witness(api, world, endpoint, policy)?;
                        if cells.iter().any(|cell| cell.site == guard.site) {
                            return None;
                        }
                        let joint = if let Some(fluid) =
                            cells.iter().find(|cell| cell.site == endpoint.pos)
                        {
                            if !matches!(physical, PhysicalBucketProvider::MonitorRegistered)
                                || fluid.before.state != before.state
                                || fluid.before.incarnation != before.incarnation
                                || fluid.before.nbt != before.nbt
                            {
                                return None;
                            }
                            true
                        } else {
                            false
                        };
                        cells.push(guard);
                        return Some(NetworkBucketPayment::Registered(RegisteredBucketPayer {
                            endpoint,
                            before,
                            slot,
                            joint,
                        }));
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
    fn prepare_amount(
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
    fn prepare_processing_return(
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

pub(crate) fn external_tanks(
    world: World<'_>,
    endpoint: Endpoint,
) -> Option<Vec<item_fluid::Tank>> {
    let handlers = fluid_handlers::require().ok()?;
    handlers
        .resources(world, endpoint.pos, endpoint.face)
        .or_else(|| {
            Some(
                handlers
                    .tanks(world, endpoint.pos, endpoint.face)?
                    .into_iter()
                    .map(|tank| item_fluid::Tank {
                        fluid: (tank.amount > 0).then_some(item_fluid::Fluid {
                            id: tank.fluid,
                            components: Vec::new(),
                        }),
                        amount: tank.amount,
                        capacity: tank.capacity,
                    })
                    .collect(),
            )
        })
}

pub(crate) fn prepare_external(
    world: World<'_>,
    endpoint: Endpoint,
    resource: &Resource,
    amount: u32,
    insert: bool,
) -> Option<(EntitySnapshot, Vec<u8>, u64)> {
    let before = world.entity_snapshot(endpoint.pos)?;
    let handlers = fluid_handlers::require().ok()?;
    let Endpoint { pos, face } = endpoint;
    let typed = !resource.components.is_empty();
    let accepted = if typed {
        // Do not identify a typed variant using the legacy fluid-ID quote.
        // Bound the offer by this real face's matching contents or room,
        // then require the registered owner's exact plan for that quantity.
        let available =
            handlers
                .resources(world, pos, face)?
                .into_iter()
                .try_fold(0u64, |sum, tank| {
                    if tank.amount == 0 {
                        return Some(sum + if insert { u64::from(tank.capacity) } else { 0 });
                    }
                    let Some(stored) = tank.fluid.filter(|fluid| fluid.id == resource.id) else {
                        return Some(sum);
                    };
                    if stored.components.is_empty()
                        || fastnbt::from_bytes::<Compound>(&stored.components).ok()?
                            != resource.components
                    {
                        return Some(sum);
                    }
                    let quantity = if insert {
                        tank.capacity.saturating_sub(tank.amount)
                    } else {
                        tank.amount
                    };
                    Some(sum + u64::from(quantity))
                })?;
        u64::from(amount).min(available) as u32
    } else if insert {
        handlers.insert(world, pos, face, &resource.id, amount, true)
    } else {
        handlers.extract(world, pos, face, &resource.id, amount, true)
    };
    if accepted == 0 || accepted > amount {
        return None;
    }
    let fluid = item_fluid::Fluid {
        id: resource.id.clone(),
        components: if typed {
            fastnbt::to_bytes(&resource.components).ok()?
        } else {
            Vec::new()
        },
    };
    let replacement = moddedmc_api::fluid_world::require_provider_plans()
        .ok()?
        .plan(world, (pos, face, &before), &fluid, accepted, insert)?;
    if typed && !crate::item_exchange::changed_image(&before.nbt, &replacement) {
        return None;
    }
    Some((before, replacement, u64::from(accepted)))
}

/// An external fill may report an accepted offer it voided. Credit a paid
/// receipt only if extracting the same exact measure from its proposed saved
/// image restores the provider's original image. This is a pure plan; the
/// actual fill and receipt still commit together with the player's container.
fn external_kept(
    world: World<'_>,
    endpoint: Endpoint,
    before: &EntitySnapshot,
    replacement: &[u8],
    resource: &Resource,
    amount: u32,
) -> Option<()> {
    let original = fastnbt::from_bytes::<Compound>(&before.nbt).ok()?;
    if fastnbt::from_bytes::<Compound>(replacement).ok()? == original {
        return None;
    }
    let after = EntitySnapshot {
        state: before.state,
        incarnation: before.incarnation,
        nbt: replacement.to_vec(),
    };
    let restored = moddedmc_api::fluid_world::require_provider_plans()
        .ok()?
        .plan(
            world,
            (endpoint.pos, endpoint.face, &after),
            &as_provider_fluid(resource)?,
            amount,
            false,
        )?;
    (fastnbt::from_bytes::<Compound>(&restored).ok()? == original).then_some(())
}

/// Replace one plain bucket and every affected cell in one durable transaction.
/// A stack of empty buckets needs a separate free slot for the filled bucket.
#[allow(clippy::too_many_arguments)]
pub(crate) fn swap_bucket(
    api: Runtime,
    world: World<'_>,
    player: Entity<'_>,
    slot: u32,
    expected: &Stack,
    result: &Stack,
    cells: &[BucketCell],
    charge: Option<&crate::wireless_energy::Charge>,
) -> bool {
    if charge.is_some_and(|charge| charge.slot == slot) {
        return false;
    }
    let Some(raw) = player.player_inventory_stack(slot) else {
        return false;
    };
    let Some(live) = Stack::parse(&raw) else {
        return false;
    };
    if !live.same_item(expected) || live.count != expected.count {
        return false;
    }
    let remaining;
    let mut slots = if live.count == 1 {
        vec![SlotEdit {
            slot,
            expected: &raw,
            replacement: &result.raw,
        }]
    } else {
        let Some(left) = live.with_count(live.count - 1) else {
            return false;
        };
        remaining = left;
        let Some(free) = (0..36).find(|&index| {
            !charge.is_some_and(|charge| charge.slot == index)
                && player.player_inventory_stack(index).is_none()
        }) else {
            return false;
        };
        vec![
            SlotEdit {
                slot,
                expected: &raw,
                replacement: &remaining,
            },
            SlotEdit {
                slot: free,
                expected: &[],
                replacement: &result.raw,
            },
        ]
    };
    if let Some(charge) = charge {
        slots.push(SlotEdit {
            slot: charge.slot,
            expected: &charge.before,
            replacement: &charge.after,
        });
    }
    let participants: Vec<_> = cells
        .iter()
        .map(|cell| Participant {
            position: cell.site,
            expected: &cell.before,
            replacement: &cell.replacement,
        })
        .collect();
    api.multi_entity_player
        .compare_player(world, player, &slots, &participants, None)
}

pub fn deposit_held(
    api: Runtime,
    ctx: &UseBlock<'_>,
    player: &Player<'_>,
    item: &Stack,
    direct_tier: Option<Tier>,
) -> bool {
    if from_bucket(item).is_none() {
        return false;
    }
    let targets = if let Some(tier) = direct_tier {
        storage_policy::Target::at(ctx.world, ctx.position, Some(tier))
            .map(|target| BucketTargets::digital(vec![target]))
    } else {
        crate::graph(api, ctx.world, ctx.position)
            .ok()
            .and_then(|net| BucketTargets::network(api, ctx.world, &net, true))
    };
    let Some(targets) = targets else {
        return false;
    };
    if !targets.has_capacity(ctx.world) {
        return false;
    }
    if !security_manager::allowed(api, ctx.world, ctx.position, player, Permission::Insert) {
        ctx.action_bar("No permission to insert resources");
        return true;
    }
    let Some(entity) = ctx.player else {
        return true;
    };
    let Some(slot) = entity.player_selected_slot().filter(|slot| *slot < 9) else {
        return true;
    };
    if deposit_bucket(api, ctx.world, entity, slot, item, &targets, player.name()) {
        ctx.action_bar("Stored 1000 mB in fluid storage");
    } else {
        ctx.action_bar("Fluid storage cannot accept a whole bucket");
    }
    true
}

/// Insert one supported whole bucket from an authoritative inventory slot.
/// Callers must check the network's insertion permission before invoking it.
pub(crate) fn deposit_bucket(
    api: Runtime,
    world: World<'_>,
    entity: Entity<'_>,
    slot: u32,
    item: &Stack,
    targets: &BucketTargets,
    actor: &str,
) -> bool {
    deposit_bucket_charged(api, world, entity, slot, item, targets, actor, None)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn deposit_bucket_charged(
    api: Runtime,
    world: World<'_>,
    entity: Entity<'_>,
    slot: u32,
    item: &Stack,
    targets: &BucketTargets,
    actor: &str,
    charge: Option<&crate::wireless_energy::Charge>,
) -> bool {
    let Some(resource) = from_bucket(item) else {
        return false;
    };
    let Some(empty) = Stack::of("minecraft:bucket") else {
        return false;
    };
    let Some(cells) = targets.prepare(world, &resource, true, Some(actor)) else {
        return false;
    };
    swap_bucket(api, world, entity, slot, item, &empty, &cells, charge)
}

/// The physical Storage Monitor's alternate ghost reads the first exact
/// extractable fluid from a real singleton container, without consuming it.
pub(crate) fn monitor_container_resource(item: &Stack) -> Option<Resource> {
    from_bucket(item).or_else(|| {
        if item.count != 1 {
            return None;
        }
        ContainerMove::inspect(&item.raw, None, FluidClick::InsertEntire)
            .map(|movement| movement.resource)
    })
}

/// The Monitor is not a Grid gesture: the release simulates its entire
/// drained measure and refuses a partial network acceptance. Preserve the
/// existing ordinary bucket route; registered containers return the owner's
/// exact transformed item and pay every affected cell together.
pub(crate) fn deposit_monitor_container(
    api: Runtime,
    world: World<'_>,
    payer: (Entity<'_>, u32),
    item: &Stack,
    resource: &Resource,
    targets: &BucketTargets,
    actor: &str,
) -> Option<u32> {
    let (entity, slot) = payer;
    if let Some(bucket) = from_bucket(item) {
        return (&bucket == resource
            && deposit_bucket(api, world, entity, slot, item, targets, actor))
        .then_some(BUCKET as u32);
    }
    if item.count != 1 {
        return None;
    }
    let movement = ContainerMove::inspect(&item.raw, None, FluidClick::InsertEntire)?;
    if &movement.resource != resource {
        return None;
    }
    let (amount, replacement) = movement.item_after(movement.limit)?;
    if amount != movement.limit {
        return None;
    }
    let result = Stack::parse(&replacement)?;
    let quote = targets.prepare_amount(world, resource, amount, true, Some(actor))?;
    if quote.accepted != amount {
        return None;
    }
    swap_bucket(api, world, entity, slot, item, &result, &quote.cells, None).then_some(amount)
}

#[derive(Clone)]
pub(crate) struct Grid {
    site: Pos,
    incarnation: u64,
    state: u32,
    opened: crate::Opened,
    wired: Option<crate::bridge::WiredGrid>,
    records: Vec<Record>,
    pub(super) preview_rows: u64,
}

/// Actual installed processing outputs; buckets stay distinct item outputs.
pub(super) fn pattern_fluids(api: Runtime, world: World<'_>, net: &Network) -> Vec<Resource> {
    pattern_fluid_outputs(crate::patterns(api, world, net, false))
}

fn pattern_fluid_outputs(repository: crate::Patterns<'_>) -> Vec<Resource> {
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

fn aggregate_network(
    api: Runtime,
    world: World<'_>,
    net: &crate::network::Network,
) -> Option<Vec<Record>> {
    aggregate_targets(world, BucketTargets::network(api, world, net, false)?)
}

fn linked_tanks(world: World<'_>, at: Endpoint) -> Option<Vec<item_fluid::Tank>> {
    fluid_handlers::require()
        .ok()?
        .resources(world, at.pos, at.face)
}

fn aggregate_targets(world: World<'_>, targets: BucketTargets) -> Option<Vec<Record>> {
    aggregate_sided_targets(world, targets, false, false)
}

fn aggregate_linked_catalogue(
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

/// A front strike has no inventory menu. Never replay a refused payment as
/// a second withdrawal or disguise a known, unsupported native payer as a recipe.
pub(super) enum MonitorPayout {
    Paid,
    Unavailable,
    Refused,
}

pub(super) fn monitor_withdraw(
    api: Runtime,
    world: World<'_>,
    site: Pos,
    player: &Player<'_>,
    resource: &Resource,
) -> MonitorPayout {
    let Some(filled) = bucket_item(resource).as_deref().and_then(Stack::of) else {
        return MonitorPayout::Unavailable;
    };
    let Ok(net) = crate::graph(api, world, site) else {
        return MonitorPayout::Refused;
    };
    let Some(targets) = BucketTargets::network(api, world, &net, false) else {
        return MonitorPayout::Refused;
    };
    let actor = player.name();
    let Some(BucketQuote {
        mut cells,
        physical,
        ..
    }) = targets
        .prepare_amount(world, resource, BUCKET as u32, false, Some(actor))
        .filter(|quote| u64::from(quote.accepted) == BUCKET)
    else {
        return MonitorPayout::Unavailable;
    };
    player
        .with_entity_context(|_, entity| {
            let snap = player_transactions::require_archive_transfers()
                .ok()?
                .snapshot(entity)?;
            // Source 3.2.1 matches any carried BUCKET item, in inventory order (including offhand);
            // the fallback stored item is specifically the plain bucket resource.
            let carried = snap.slots.iter().enumerate().find_map(|(i, raw)| {
                let s = Stack::parse(raw)?;
                (s.id == "minecraft:bucket").then_some((i, s))
            });
            let paid_from_inventory = carried.is_some();
            let mut native_payment = None;
            let mut after = snap.slots.clone();
            if let Some((i, s)) = carried {
                after[i] = if s.count == 1 {
                    Vec::new()
                } else {
                    s.with_count(s.count - 1)?
                };
            } else {
                let plain = Stack::of("minecraft:bucket")?;
                // The same owner-planned payment admits an inventory destination
                // or a drop. Only the live Host player image chooses which.
                let mixed_network = matches!(physical, PhysicalMeasure::One(_, amount) if (1..BUCKET as u32).contains(&amount))
                    && (2..=3).contains(&cells.len())
                    && resource.components.is_empty()
                    && matches!(resource.id.as_str(), "minecraft:water" | "minecraft:lava")
                    && containers::require_player_registered_bucket_provider().is_ok();
                // A true full main inventory and a wholly owned measure use
                // the independent registered blank suffix, not a fabricated
                // physical fluid provider or a caller-selected ground item.
                let owned_registered_scope = matches!(physical, PhysicalMeasure::None)
                    && snap.slots.get(..36).is_some_and(|slots| slots.iter().all(|raw| !raw.is_empty()))
                    && cells.len() == 1
                    && resource.components.is_empty()
                    && matches!(resource.id.as_str(), "minecraft:water" | "minecraft:lava")
                    && containers::require_player_owned_registered_bucket().is_ok()
                    && monitor_owned_fluid_cells(api, &net, site, &cells);
                let owned_registered = if owned_registered_scope {
                    let Some(present) = monitor_owned_registered_blank(api, world, &net, &targets, &plain) else {
                        // An actual opted-in selected provider whose live quote
                        // is unknown is not evidence of an empty source.
                        return Some(MonitorPayout::Refused);
                    };
                    present
                } else {
                    false
                };
                let payment = if mixed_network || owned_registered {
                    PhysicalBucketProvider::MonitorRegistered
                } else {
                    PhysicalBucketProvider::Monitor
                };
                match targets.pay_empty_bucket(api, world, &plain, actor, &mut cells, payment) {
                    Some(NetworkBucketPayment::Cells) => {}
                    Some(NetworkBucketPayment::Native {
                        endpoint,
                        state,
                        slot,
                        expected,
                    }) => {
                        native_payment = Some((endpoint, state, slot, expected));
                    }
                    Some(NetworkBucketPayment::Registered(payer)) if mixed_network => {
                        let PhysicalMeasure::One(endpoint, amount) = physical else {
                            return Some(MonitorPayout::Refused);
                        };
                        return Some(if settle_monitor_provider(
                            api,
                            world,
                            (site, net.controller),
                            entity,
                            MonitorProviderQuote {
                                endpoint,
                                amount,
                                resource,
                                cells: &cells,
                                payer: MonitorProviderPayer::Registered(payer),
                            },
                        )
                        .unwrap_or(false) {
                            MonitorPayout::Paid
                        } else {
                            MonitorPayout::Refused
                        });
                    }
                    Some(NetworkBucketPayment::Registered(payer)) if owned_registered => {
                        return Some(if settle_monitor_owned_registered(
                            api, world, (&net, site), entity, resource, &cells, payer,
                        ).unwrap_or(false) {
                            MonitorPayout::Paid
                        } else {
                            MonitorPayout::Refused
                        });
                    }
                    Some(NetworkBucketPayment::Registered(_)) => {
                        return Some(MonitorPayout::Refused);
                    }
                    None => {
                        return Some(if mixed_network || owned_registered {
                            MonitorPayout::Refused
                        } else {
                            MonitorPayout::Unavailable
                        });
                    }
                }
                // Existing V21 still owns the registered payer path above.
                // The selected native or owned blank only enters the new
                // mixed-fluid settlement when both route pieces were measured.
                if mixed_network
                    && containers::require_player_network_bucket_provider().is_ok()
                    && let PhysicalMeasure::One(endpoint, amount) = physical
                {
                    let native = native_payment.as_ref().map(
                        |(endpoint, state, slot, expected)| MonitorNativeBucket {
                            endpoint: *endpoint,
                            state: *state,
                            slot: *slot,
                            expected,
                        },
                    );
                    let paid = settle_monitor_provider(
                        api,
                        world,
                        (site, net.controller),
                        entity,
                        MonitorProviderQuote {
                            endpoint,
                            amount,
                            resource,
                            cells: &cells,
                            payer: MonitorProviderPayer::Network(native),
                        },
                    )
                    .unwrap_or(false);
                    return Some(if paid {
                        MonitorPayout::Paid
                    } else {
                        MonitorPayout::Refused
                    });
                }
            }
            let dest = after[..36].iter().position(Vec::is_empty);
            use moddedmc_api::containers::{self, LinkedItemEnd, PlayerBucket};
            if (native_payment.is_some() || cells.len() > 1)
                && cells
                    .iter()
                    .all(|cell| crate::blocks::kind(api.content, cell.before.state).is_some())
                && let Ok(settlement) = containers::require_player_bucket()
            {
                let source = native_payment
                    .as_ref()
                    .map(|(endpoint, state, slot, expected)| LinkedItemEnd::Native {
                        position: endpoint.pos,
                        state: *state,
                        slot: *slot,
                        face: endpoint.face,
                        expected,
                    });
                let participants = cells
                    .iter()
                    .map(|cell| Participant {
                        position: cell.site,
                        expected: &cell.before,
                        replacement: &cell.replacement,
                    })
                    .collect::<Vec<_>>();
                let paid = settlement.fill(
                    world,
                    entity,
                    PlayerBucket {
                        source,
                        cells: &participants,
                        fluid: &resource.id,
                        carried: paid_from_inventory,
                    },
                );
                return Some(if paid {
                    MonitorPayout::Paid
                } else {
                    MonitorPayout::Refused
                });
            }
            if native_payment.is_none()
                && paid_from_inventory
                && dest.is_none()
                && cells.len() > 1
                && let PhysicalMeasure::One(endpoint, amount) = physical
            {
                let paid = settle_monitor_provider(
                    api,
                    world,
                    (site, net.controller),
                    entity,
                    MonitorProviderQuote {
                        endpoint,
                        amount,
                        resource,
                        cells: &cells,
                        payer: MonitorProviderPayer::Carried,
                    },
                )
                .unwrap_or(false);
                return Some(if paid {
                    MonitorPayout::Paid
                } else {
                    MonitorPayout::Refused
                });
            }
            if native_payment.is_some() || (dest.is_none() && cells.len() > 1) {
                // No speculative payment when a needed settlement or physical payer is absent.
                return Some(MonitorPayout::Refused);
            }
            if let Some(i) = dest {
                after[i].clone_from(&filled.raw);
            }
            let slots = snap
                .slots
                .iter()
                .zip(&after)
                .enumerate()
                .filter(|(_, (a, b))| a != b)
                .map(|(i, (expected, replacement))| SlotEdit {
                    slot: i as u32,
                    expected,
                    replacement,
                })
                .collect::<Vec<_>>();
            let ok = if dest.is_some() {
                let participants = cells
                    .iter()
                    .map(|c| Participant {
                        position: c.site,
                        expected: &c.before,
                        replacement: &c.replacement,
                    })
                    .collect::<Vec<_>>();
                api.multi_entity_player
                    .compare_player(world, entity, &slots, &participants, None)
            } else if let [cell] = cells.as_slice() {
                // No block placement/removal occurs: use the existing paid content
                // exchange, not a player block-replacement permission on the bank.
                let source = player_transactions::BlockEntityEdit {
                    position: cell.site,
                    expected: &cell.before,
                    replacement: &cell.replacement,
                };
                if let [slot] = slots.as_slice() {
                    api.player_transactions.compare_block_drop(
                        world,
                        entity,
                        SlotEdit {
                            slot: slot.slot,
                            expected: slot.expected,
                            replacement: slot.replacement,
                        },
                        source,
                        &filled.raw,
                    )
                } else if slots.is_empty() {
                    api.block_overflow_give
                        .give_block(world, entity, &filled.raw, source)
                } else {
                    false
                }
            } else {
                // Multi-record output needs an atomic content-cell and player drop
                // operation. Never pay a partial source or echo the output on refusal.
                false
            };
            Some(if ok {
                MonitorPayout::Paid
            } else {
                MonitorPayout::Refused
            })
        })
        .flatten()
        .unwrap_or(MonitorPayout::Refused)
}

fn direct_monitor_neighbor(a: Pos, b: Pos) -> bool {
    (0..6).any(|face| crate::network::neighbor(a, face) == Some(b))
}

fn monitor_owned_fluid_cells<'a>(
    api: Runtime,
    net: &Network,
    site: Pos,
    cells: impl IntoIterator<Item = &'a BucketCell>,
) -> bool {
    let mut count = 0;
    let direct = direct_monitor_neighbor(site, net.controller)
        && net.nodes.get(&site).is_some_and(|node| node.role == Role::StorageMonitor)
        && cells.into_iter().all(|cell| {
            count += 1;
            direct_monitor_neighbor(net.controller, cell.site)
                && net.nodes.get(&cell.site).is_some_and(|node| node.role == Role::Storage)
                && blocks::kind(api.content, cell.before.state)
                    .is_some_and(|(definition, _)| definition.id == "refinedstorage:64b_fluid_storage_block")
                && crate::item_exchange::changed_image(&cell.before.nbt, &cell.replacement)
        });
    direct && count == 1
}

/// Only the direct ordinary registered contact with a real extractable blank
/// selects the new route. A cut, an exact empty view or an unrelated provider
/// keeps the prior Monitor's existing unavailable/preview behavior.
fn monitor_owned_registered_blank(
    api: Runtime,
    world: World<'_>,
    net: &Network,
    targets: &BucketTargets,
    plain: &Stack,
) -> Option<bool> {
    let [(endpoint, policy)] = targets.external.as_slice() else {
        return Some(false);
    };
    let station = crate::network::neighbor(endpoint.pos, endpoint.face)?;
    if !direct_monitor_neighbor(net.controller, station)
        || !policy.can_extract
        || policy.redstone != storage_policy::Redstone::Ignore
    {
        return Some(false);
    }
    let Some(before) = world.entity_snapshot(endpoint.pos) else {
        return Some(false);
    };
    if api.content.describe_state(before.state)?.split('[').next()? != "sophisticatedstorage:barrel"
        || !api.containers.has_handler(world, endpoint.pos, endpoint.face)
    {
        return Some(false);
    }
    Some(matches!(
        crate::fluid_processing::monitor_bucket_quote(world, *endpoint, before, plain)?,
        crate::fluid_processing::LinkedBucketQuote::Slot { .. }
    ))
}

fn settle_monitor_owned_registered(
    api: Runtime,
    world: World<'_>,
    (net, monitor): (&Network, Pos),
    player: Entity<'_>,
    resource: &Resource,
    cells: &[BucketCell],
    payer: RegisteredBucketPayer,
) -> Option<bool> {
    let station = crate::network::neighbor(payer.endpoint.pos, payer.endpoint.face)?;
    if payer.joint
        || !direct_monitor_neighbor(net.controller, station)
        || net.nodes.get(&station)?.role != Role::External
        || api.content.describe_state(payer.before.state)?.split('[').next()? != "sophisticatedstorage:barrel"
    {
        return None;
    }
    let item_guard = cells.iter().find(|cell| cell.site == station)?;
    let policy = External::decode(&fastnbt::from_bytes(&item_guard.before.nbt).ok()?)?;
    if policy.redstone != storage_policy::Redstone::Ignore
        || !policy.permits_item(&Stack::of("minecraft:bucket")?, false)
        || item_guard.before.nbt != item_guard.replacement
    {
        return None;
    }
    let fluid = cells.iter().filter(|cell| cell.site != station).collect::<Vec<_>>();
    if !monitor_owned_fluid_cells(api, net, monitor, fluid.iter().copied()) {
        return None;
    }
    let monitor_before = world.entity_snapshot(monitor)?;
    let root_before = world.entity_snapshot(net.controller)?;
    if blocks::node(api.content, monitor_before.state)?.role != Role::StorageMonitor
        || blocks::node(api.content, root_before.state)?.role != Role::Controller
    {
        return None;
    }
    let guards = [
        Participant { position: monitor, expected: &monitor_before, replacement: &monitor_before.nbt },
        Participant { position: net.controller, expected: &root_before, replacement: &root_before.nbt },
        Participant { position: station, expected: &item_guard.before, replacement: &item_guard.before.nbt },
    ];
    let [cell] = fluid.as_slice() else {
        return None;
    };
    let owned = Participant {
        position: cell.site, expected: &cell.before, replacement: &cell.replacement,
    };
    Some(containers::require_player_owned_registered_bucket().ok()?.fill(
        world, player, containers::PlayerOwnedRegisteredBucketPayment {
            payer: containers::ItemSnapshotCell {
                world, position: payer.endpoint.pos, face: payer.endpoint.face, before: &payer.before,
            },
            slot: payer.slot,
            guards: &guards,
            cell: &owned,
            fluid: &resource.id,
        },
    ))
}

struct MonitorNativeBucket<'a> {
    endpoint: Endpoint,
    state: u32,
    slot: u32,
    expected: &'a [u8],
}

enum MonitorProviderPayer<'a> {
    Carried,
    Registered(RegisteredBucketPayer),
    Network(Option<MonitorNativeBucket<'a>>),
}

struct MonitorProviderQuote<'a> {
    endpoint: Endpoint,
    amount: u32,
    resource: &'a Resource,
    cells: &'a [BucketCell],
    payer: MonitorProviderPayer<'a>,
}

fn settle_monitor_provider(
    api: Runtime,
    world: World<'_>,
    (monitor, controller): (Pos, Pos),
    player: Entity<'_>,
    plan: MonitorProviderQuote<'_>,
) -> Option<bool> {
    let MonitorProviderQuote {
        endpoint,
        amount,
        resource,
        cells,
        payer,
    } = plan;
    let provider = cells.iter().find(|cell| cell.site == endpoint.pos)?;
    let station = crate::network::neighbor(endpoint.pos, endpoint.face)?;
    let external = world.entity_snapshot(station)?;
    let node = blocks::node(api.content, external.state)?;
    let policy = External::decode(&fastnbt::from_bytes(&external.nbt).ok()?)?;
    if node.role != Role::External
        || node.face != (endpoint.face ^ 1)
        || !policy.permits_fluid(resource, false)
        || policy.redstone != storage_policy::Redstone::Ignore
    {
        return None;
    }
    let guards = [
        (monitor, world.entity_snapshot(monitor)?),
        (controller, world.entity_snapshot(controller)?),
        (station, external),
    ];
    let guards = guards.each_ref().map(|(position, expected)| Participant {
        position: *position,
        expected,
        replacement: &expected.nbt,
    });
    let joint = if let MonitorProviderPayer::Registered(payer) = &payer {
        if payer.joint
            && (payer.endpoint != endpoint
                || payer.before.state != provider.before.state
                || payer.before.incarnation != provider.before.incarnation
                || payer.before.nbt != provider.before.nbt)
        {
            return None;
        }
        payer.joint
    } else {
        false
    };
    let item_contact = match &payer {
        MonitorProviderPayer::Registered(payer) => Some(payer.endpoint),
        MonitorProviderPayer::Network(Some(payer)) => Some(payer.endpoint),
        MonitorProviderPayer::Carried | MonitorProviderPayer::Network(None) => None,
    };
    let item_guard = if let Some(contact) = item_contact {
        let attached = crate::network::neighbor(contact.pos, contact.face)?;
        let guard = cells.iter().find(|cell| cell.site == attached)?;
        let policy = External::decode(&fastnbt::from_bytes(&guard.before.nbt).ok()?)?;
        if policy.redstone != storage_policy::Redstone::Ignore
            || (attached == station) != joint
        {
            return None;
        }
        if joint
            && (guard.before.state != guards[2].expected.state
                || guard.before.incarnation != guards[2].expected.incarnation
                || guard.before.nbt != guards[2].expected.nbt
                || !policy.permits_item(&Stack::of("minecraft:bucket")?, false))
        {
            return None;
        }
        Some(guard)
    } else {
        None
    };
    let mut owned = Vec::new();
    for cell in cells.iter().filter(|cell| {
        cell.site != endpoint.pos && item_guard.is_none_or(|guard| guard.site != cell.site)
    }) {
        // Every changed consumer cell is owned. The Host independently
        // re-plans each admitted foreign provider from its exact saved image.
        blocks::kind(api.content, cell.before.state)?;
        owned.push(Participant {
            position: cell.site,
            expected: &cell.before,
            replacement: &cell.replacement,
        });
    }
    let fluid = as_provider_fluid(resource)?;
    let provider = LinkedFluidProvider {
        target: (endpoint.pos, endpoint.face, &provider.before),
        fluid: &fluid,
        amount,
        insert: false,
    };
    let owned_amount = (BUCKET as u32).checked_sub(amount)?;
    let item_guard = item_guard.map(|guard| Participant {
        position: guard.site,
        expected: &guard.before,
        replacement: &guard.before.nbt,
    });
    let paid = match payer {
        MonitorProviderPayer::Carried => containers::require_player_bucket_provider().ok()?.fill(
            world,
            player,
            containers::PlayerBucketProviderPayment {
                provider,
                local_guards: &guards,
                cells: &owned,
                owned_amount,
            },
        ),
        MonitorProviderPayer::Registered(payer) if payer.joint => {
            let _ = item_guard?;
            containers::require_player_joint_bucket_provider().ok()?.fill(
                world,
                player,
                containers::PlayerJointBucketProviderPayment {
                    provider,
                    slot: payer.slot,
                    guards: &guards,
                    cells: &owned,
                    owned_amount,
                },
            )
        }
        MonitorProviderPayer::Registered(payer) => {
            let [monitor, controller, exterior] = guards;
            containers::require_player_registered_bucket_provider()
                .ok()?
                .fill(
                    world,
                    player,
                    containers::PlayerRegisteredBucketProviderPayment {
                        provider,
                        payer: ItemSnapshotCell {
                            world,
                            position: payer.endpoint.pos,
                            face: payer.endpoint.face,
                            before: &payer.before,
                        },
                        slot: payer.slot,
                        guards: &[monitor, controller, exterior, item_guard?],
                        cells: &owned,
                        owned_amount,
                    },
                )
        }
        MonitorProviderPayer::Network(native) => {
            let mut witnesses = Vec::from(guards);
            if let Some(item_guard) = item_guard {
                witnesses.push(item_guard);
            }
            containers::require_player_network_bucket_provider()
                .ok()?
                .fill(
                    world,
                    player,
                    containers::PlayerNetworkBucketProviderPayment {
                        provider,
                        native: native.map(|payer| containers::LinkedItemEnd::Native {
                            position: payer.endpoint.pos,
                            state: payer.state,
                            slot: payer.slot,
                            face: payer.endpoint.face,
                            expected: payer.expected,
                        }),
                        guards: &witnesses,
                        cells: &owned,
                        owned_amount,
                    },
                )
        }
    };
    Some(paid)
}

pub fn show(
    api: Runtime,
    ctx: &Action<'_>,
    site: Pos,
    opened: crate::Opened,
    wired: Option<crate::bridge::WiredGrid>,
    query: &str,
) {
    let Some(snapshot) = ctx.world.entity_snapshot(site) else {
        return;
    };
    if !blocks::node(api.content, snapshot.state).is_some_and(|node| {
        if opened.wireless() {
            !opened.monitor()
                && if wired.is_some_and(crate::bridge::WiredGrid::wireless) {
                    node.role == Role::Wireless && charged_receiver_available(opened, wired)
                } else {
                    node.role == Role::Controller
                }
        } else {
            matches!(node.role, Role::Grid | Role::CraftingGrid)
        }
    }) {
        return;
    }
    let grid = Grid {
        site,
        incarnation: snapshot.incarnation,
        state: snapshot.state,
        opened,
        wired,
        records: Vec::new(),
        preview_rows: 0,
    };
    let _ = catalogue::open(api, ctx.world, &ctx.player, Target::Fluid(grid), 0, query);
}

impl Grid {
    pub fn valid(
        &self,
        api: Runtime,
        world: World<'_>,
        player: &Player<'_>,
        dimension: &str,
    ) -> bool {
        (if self.opened.wireless() {
            crate::wireless_access(api, world, player, self.site, self.opened)
                && (self.opened.valid(player, dimension, self.site)
                    || self.depleted(player, dimension))
        } else {
            crate::within_reach(player, dimension, self.site)
        }) && world.entity_snapshot(self.site).is_some_and(|snapshot| {
            snapshot.incarnation == self.incarnation
                && blocks::same_view_state(api.content, self.state, snapshot.state)
        }) && security_manager::allowed(api, world, self.site, player, Permission::Open)
            && self.wired.is_none_or(|bound| {
                crate::with_grid_network(api, world, self.site, Some(bound), |source, net| {
                    security_manager::allowed(api, source, net.controller, player, Permission::Open)
                        .then_some(())
                })
                .is_some()
            })
    }

    pub fn draw(
        &mut self,
        api: Runtime,
        world: World<'_>,
        player: &Player<'_>,
        page: &mut Page,
    ) -> Option<Layout> {
        if self.depleted(player, world.dimension_id()?) {
            let (empty, mut layout) = page.select(Vec::new(), EXTRACT);
            self.records = empty;
            self.preview_rows = 0;
            layout.title = self.opened.label().to_owned();
            return Some(layout);
        }
        let preferences = grid_preferences::get(world, player);
        let (mut records, history, craftable) =
            crate::with_grid_network(api, world, self.site, self.wired, |source, net| {
                let mut history = Vec::new();
                if preferences.sort == Sort::LastModified {
                    for target in storage_policy::targets(api, source, net, true)? {
                        history.extend(target.fluid_tracked(source)?);
                    }
                }
                if let Some(link) = self.wired.filter(|link| link.wireless()) {
                    // Ordinary paid roots may show their owned bucket outputs
                    // without dispatching a foreign provider or warming a cache.
                    let records = charged_bucket::records(api, world, source, net, link)?;
                    let craftable = if charged_receiver_available(self.opened, Some(link)) {
                        link.ordinary_wireless_orders(api, world, source, net)
                            .map(|orders| {
                                pattern_fluid_outputs(crate::patterns_admitted(
                                    api, source, &orders, false,
                                ))
                                .into_iter()
                                .filter(Resource::plain_bucket_fluid)
                                .collect()
                            })
                            .unwrap_or_default()
                    } else {
                        Vec::new()
                    };
                    return Some((records, history, craftable));
                }
                if self.wired.is_none() || containers::require_linked_registered_bucket().is_ok() {
                    crate::fluid_processing::warm(api, source, net);
                }
                if self.wired.is_some() {
                    let mut records = aggregate_linked_catalogue(api, source, net)?;
                    if combined_banks::supported()
                        && let Some(link) = self.wired
                        && let Some(banks) =
                            combined_banks::Banks::of(api, world, source, net, link, false)
                    {
                        banks.records(&mut records)?;
                    }
                    Some((records, history, pattern_fluids(api, source, net)))
                } else {
                    Some((
                        aggregate_network(api, source, net)?,
                        history,
                        pattern_fluids(api, source, net),
                    ))
                }
            })?;
        for resource in &craftable {
            if !records.iter().any(|r| &r.resource == resource) {
                records.push(Record {
                    resource: resource.clone(),
                    amount: 0,
                });
            }
        }
        prepare_records(
            api,
            &mut records,
            preferences,
            &history,
            &page.query,
            &craftable,
        );
        let (shown, mut layout) = page.select(records, EXTRACT);
        self.preview_rows = shown.iter().enumerate().fold(0, |mask, (n, record)| {
            if craftable.contains(&record.resource) {
                mask | (1 << n)
            } else {
                mask
            }
        });
        self.records = shown;
        for (i, record) in self.records.iter().enumerate() {
            layout.slots[i] = record.icon();
        }
        layout.title = page.title("Fluid storage");
        layout.button(49, BACK, "minecraft:chest", "Back to items");
        grid_preferences::buttons(
            preferences,
            &mut layout.slots,
            &mut layout.controls,
            [50, 51, 52],
        );
        Some(layout)
    }

    /// The exact physical payer remains in the viewer's open Fluid Grid. Only
    /// the powered Controller's owned digital cells are offered to the host.
    fn deposit_linked_bucket(
        &self,
        api: Runtime,
        ctx: &Action<'_>,
        link: crate::bridge::WiredGrid,
        carried: ContainerSource<'_>,
    ) -> Option<()> {
        use moddedmc_api::containers::{self, CatalogueView, LinkedBucketPayer};
        let item = Stack::parse(carried.observed())?;
        let fluid = from_bucket(&item)?;
        if !matches!(fluid.id.as_str(), "minecraft:water" | "minecraft:lava") {
            return None;
        }
        let payer = match carried.physical {
            Some((slot, stack)) if ctx.quick_move && carried.cursor.is_empty() => {
                LinkedBucketPayer::MainSlot(u8::try_from(slot).ok()?, stack)
            }
            None if !ctx.quick_move => LinkedBucketPayer::Cursor,
            _ => return None,
        };
        let settlement = containers::require_linked_carried_catalogue_deposit().ok()?;
        crate::bridge::with_wired_grid(
            api,
            ctx.world,
            self.site,
            Some(link),
            |destination, net, link| {
                if !security_manager::allowed(
                    api,
                    destination,
                    net.controller,
                    &ctx.player,
                    Permission::Open,
                ) || !security_manager::allowed(
                    api,
                    destination,
                    net.controller,
                    &ctx.player,
                    Permission::Insert,
                ) {
                    return None;
                }
                let cells = linked_bucket_cells(
                    api,
                    destination,
                    net,
                    link,
                    &fluid,
                    true,
                    ctx.player.name(),
                )?;
                let participants = cells
                    .iter()
                    .map(|cell| Participant {
                        position: cell.site,
                        expected: &cell.before,
                        replacement: &cell.replacement,
                    })
                    .collect::<Vec<_>>();
                settlement
                    .deposit(
                        destination,
                        CatalogueView {
                            player: &ctx.player,
                            menu: (api.matrix_kind, ctx.inventory),
                            cursor: carried.cursor,
                        },
                        &participants,
                        &fluid.id,
                        payer,
                    )
                    .then_some(())
            },
        )?;
        ctx.player.action_bar("Stored 1000 mB in fluid storage");
        let _ = catalogue::redraw_fluid(api, ctx.world, &ctx.player, ctx.inventory);
        Some(())
    }

    fn withdraw_linked_bucket(
        &self,
        api: Runtime,
        ctx: &Action<'_>,
        link: crate::bridge::WiredGrid,
        displayed: &Record,
        gesture: FluidClick,
    ) -> Option<()> {
        use moddedmc_api::containers::{
            self, ItemSnapshotCell, LinkedCarriedCatalogueBucket, LinkedNetworkCatalogueBucket,
            LinkedRegisteredBucket, LinkedRegisteredBucketPayment,
        };

        enum Payer {
            Carried(LinkedCarriedCatalogueBucket),
            Network {
                digital: LinkedNetworkCatalogueBucket,
                registered: Option<LinkedRegisteredBucket>,
            },
        }

        let cursor = api
            .cursor
            .get(&ctx.player, api.matrix_kind, ctx.inventory)?;
        if gesture.deposit_only()
            || !cursor.is_empty()
            || !displayed.resource.components.is_empty()
            || !matches!(
                displayed.resource.id.as_str(),
                "minecraft:water" | "minecraft:lava"
            )
        {
            return None;
        }
        // One genuine result can be settled only once. Choose from the actual
        // inventory before either ABI consumes the typed click; both Host
        // paths recheck the chosen payer under the saved player fence.
        let has_carried = ctx
            .player
            .with_entity_context(|_, entity| CarriedBucket::find(entity).is_some())?;
        let payer = if has_carried {
            Payer::Carried(containers::require_linked_carried_catalogue_bucket().ok()?)
        } else {
            Payer::Network {
                digital: containers::require_linked_network_catalogue_bucket().ok()?,
                registered: (!link.wireless())
                    .then(|| containers::require_linked_registered_bucket().ok())
                    .flatten(),
            }
        };
        let paid = crate::bridge::with_wired_grid(
            api,
            ctx.world,
            self.site,
            Some(link),
            |source, net, link| {
                if !security_manager::allowed(
                    api,
                    source,
                    net.controller,
                    &ctx.player,
                    Permission::Open,
                ) || !security_manager::allowed(
                    api,
                    source,
                    net.controller,
                    &ctx.player,
                    Permission::Extract,
                ) {
                    return None;
                }
                if gesture == FluidClick::Right {
                    let current = aggregate_linked_catalogue(api, source, net)?;
                    if u64::from(gesture.available(displayed.amount)) < BUCKET
                        || !current.iter().any(|record| record == displayed)
                    {
                        return None;
                    }
                }
                let actor = ctx.player.name();
                // The old empty-cursor routes can only settle digital stock. Do
                // not leapfrog a selected registered side to pay those instead.
                if let Ok(live) = containers::require_linked_catalogue_fluid_provider()
                    && containers::require_linked_catalogue_bucket_provider().is_ok()
                {
                    let targets =
                        BucketTargets::linked_catalogue(api, source, net, false, Some(live))?;
                    if !targets.external.is_empty() {
                        let movement = ContainerMove::inspect(
                            &Stack::of("minecraft:bucket")?.raw,
                            Some(displayed),
                            gesture,
                        )?;
                        let (_, _, quote) = movement.prepare(|amount| {
                            targets.prepare_linked(source, Some(live), &movement, amount, actor)
                        })?;
                        if quote.tank.is_some() {
                            ctx.player.action_bar(
                                "Hold one empty bucket on the cursor to draw from this Tank",
                            );
                            return None;
                        }
                    }
                }
                let (paid, registered_payer) = match payer {
                    Payer::Carried(_) => (
                        linked_bucket_cells(
                            api,
                            source,
                            net,
                            link,
                            &displayed.resource,
                            false,
                            actor,
                        )?,
                        None,
                    ),
                    Payer::Network { registered, .. } => linked_network_bucket_cells(
                        api,
                        source,
                        net,
                        link,
                        &displayed.resource,
                        actor,
                        registered.is_some(),
                    )?,
                };
                let participants = paid
                    .iter()
                    .map(|cell| Participant {
                        position: cell.site,
                        expected: &cell.before,
                        replacement: &cell.replacement,
                    })
                    .collect::<Vec<_>>();
                let view = containers::CatalogueView {
                    player: &ctx.player,
                    menu: (api.matrix_kind, ctx.inventory),
                    cursor: &cursor,
                };
                let fluid = displayed.resource.id.as_str();
                match payer {
                    Payer::Carried(settlement) => {
                        settlement.fill(source, view, &participants, fluid, ctx.quick_move)
                    }
                    Payer::Network {
                        digital,
                        registered,
                    } => match registered_payer {
                        None => digital.fill(source, view, &participants, fluid, ctx.quick_move),
                        Some(payer) => {
                            let local = crate::bridge::route_witnesses(
                                ctx.world,
                                [self.site, link.receiver_guard()],
                            )?;
                            registered?.fill(
                                source,
                                view,
                                LinkedRegisteredBucketPayment {
                                    local_guards: &crate::bridge::route_participants(&local),
                                    remote_cells: &participants,
                                    provider: ItemSnapshotCell {
                                        world: source,
                                        position: payer.endpoint.pos,
                                        face: payer.endpoint.face,
                                        before: &payer.before,
                                    },
                                    slot: payer.slot,
                                    fluid,
                                    quick_move: ctx.quick_move,
                                },
                            )
                        }
                    },
                }
                .then_some(())
            },
        );
        paid?;
        ctx.player
            .action_bar("Extracted 1000 mB from fluid storage");
        let _ = catalogue::redraw_fluid(api, ctx.world, &ctx.player, ctx.inventory);
        Some(())
    }

    fn withdraw_network_bucket(
        &self,
        api: Runtime,
        ctx: &Action<'_>,
        resource: &Resource,
        charge: Option<&crate::wireless_energy::Charge>,
    ) -> Option<()> {
        let world = ctx.world;
        let empty = Stack::of("minecraft:bucket")?;
        let filled = Stack::of(&bucket_item(resource)?)?;
        let committed =
            ctx.player.with_entity_context(|_, entity| {
                let snapshot = player_transactions::require_archive_transfers()
                    .ok()?
                    .snapshot(entity)?;
                if !snapshot.cursor.is_empty()
                    || carried_bucket_slots().any(|slot| {
                        snapshot
                            .slots
                            .get(slot)
                            .and_then(|raw| Stack::parse(raw))
                            .is_some_and(|stack| stack.same_item(&empty))
                    })
                {
                    // The released order prefers a container on the cursor, then
                    // a plain carried bucket, even if its result doesn't fit.
                    return None;
                }
                let destination =
                    if ctx.quick_move {
                        Some(snapshot.slots[..36].iter().enumerate().find_map(
                            |(slot, bytes)| {
                                (bytes.is_empty()
                                    && !charge.is_some_and(|pay| pay.slot as usize == slot))
                                .then_some((slot, bytes.as_slice()))
                            },
                        )?)
                    } else {
                        None
                    };
                let net = crate::graph(api, world, self.site).ok()?;
                let targets = BucketTargets::network(api, world, &net, false)?;
                let actor = ctx.player.name();
                let mut cells = targets.prepare(world, resource, false, Some(actor))?;
                let native = moddedmc_api::containers::require_catalogue_bucket().ok();
                let payment = targets.pay_empty_bucket(
                    api,
                    world,
                    &empty,
                    actor,
                    &mut cells,
                    // The existing legacy view permits a live, provider-planned
                    // foreign cell. Typed catalogues may only settle owned cells.
                    if native.is_some() && !catalogue::typed_fluids(ctx.inventory) {
                        PhysicalBucketProvider::LegacyCatalogue
                    } else {
                        PhysicalBucketProvider::None
                    },
                )?;
                let participants = cells
                    .iter()
                    .map(|cell| Participant {
                        position: cell.site,
                        expected: &cell.before,
                        replacement: &cell.replacement,
                    })
                    .collect::<Vec<_>>();
                if let NetworkBucketPayment::Native {
                    endpoint,
                    state,
                    slot,
                    expected,
                } = payment
                {
                    let shown = self
                        .records
                        .get(usize::try_from(ctx.tag.checked_sub(EXTRACT)?).ok()?)?;
                    if !aggregate_network(api, world, &net)?
                        .iter()
                        .any(|entry| entry == shown)
                    {
                        return None;
                    }
                    return native?
                        .fill(
                            world,
                            moddedmc_api::containers::CatalogueView {
                                player: &ctx.player,
                                menu: (api.matrix_kind, ctx.inventory),
                                cursor: &snapshot.cursor,
                            },
                            moddedmc_api::containers::CatalogueBucket {
                                source: moddedmc_api::containers::LinkedItemEnd::Native {
                                    position: endpoint.pos,
                                    state,
                                    slot,
                                    face: endpoint.face,
                                    expected: &expected,
                                },
                                cells: &participants,
                                fluid: &resource.id,
                                quick: ctx.quick_move,
                                device: charge.map(crate::player_storage::device),
                            },
                        )
                        .then_some(());
                }
                settle_container_menu(
                    api,
                    ctx,
                    entity,
                    ContainerSource::network_result(&snapshot.cursor, destination)?,
                    &filled.raw,
                    &participants,
                    charge,
                )
            })?;
        committed?;
        ctx.player
            .action_bar("Extracted 1000 mB from fluid storage");
        // The live cursor now owns the fill; reopening would return it.
        let _ = catalogue::redraw_fluid(api, world, &ctx.player, ctx.inventory);
        Some(())
    }

    pub fn action(&self, api: Runtime, ctx: &Action<'_>, page: &Page, dimension: &str) {
        self.action_with(api, ctx, page, dimension, FluidClick::Entire);
    }

    pub(crate) fn catalogue_action(
        &self,
        api: Runtime,
        ctx: &Action<'_>,
        page: &Page,
        dimension: &str,
        slot: usize,
        mode: FluidClick,
    ) {
        let action = Action::click(
            ctx.player,
            ctx.world,
            ctx.inventory,
            EXTRACT + slot as u64,
            ctx.quick_move,
        );
        self.action_with(api, &action, page, dimension, mode);
    }

    pub(super) fn preview_row(&self, api: Runtime, ctx: &Action<'_>, slot: usize) {
        if slot < catalogue::CAPACITY
            && self.preview_rows & (1 << slot) != 0
            && let Some(record) = self.records.get(slot)
        {
            self.preview_fluid(api, ctx, record);
        }
    }

    fn preview_fluid(&self, api: Runtime, ctx: &Action<'_>, shown: &Record) {
        let allowed = crate::request::with_owner(
            api,
            ctx.world,
            self.site,
            &ctx.player,
            self.wired,
            self.opened,
            |source, owner, admitted| {
                let net = if let Some(orders) = admitted {
                    orders.net.clone()
                } else {
                    crate::graph(api, source, owner).ok()?
                };
                let current = if let Some(link) = self.wired.filter(|link| link.wireless()) {
                    charged_bucket::records(api, ctx.world, source, &net, link)?
                } else if self.wired.is_some() {
                    aggregate_linked_catalogue(api, source, &net)?
                } else {
                    aggregate_network(api, source, &net)?
                };
                let craftable = if let Some(orders) = admitted {
                    pattern_fluid_outputs(crate::patterns_admitted(api, source, orders, false))
                } else {
                    pattern_fluids(api, source, &net)
                };
                (craftable.contains(&shown.resource)
                    && current
                        .iter()
                        .find(|r| r.resource == shown.resource)
                        .map_or(0, |r| r.amount)
                        == shown.amount)
                    .then_some(())
            },
        );
        if allowed.is_none() {
            return;
        }
        let _ = crate::show_view_scoped(
            &ctx.player,
            ctx.world,
            self.site,
            0,
            self.opened,
            crate::ViewMode::Request(
                crate::autocrafting::Resource::Fluid(shown.resource.clone()),
                BUCKET,
            ),
            self.wired,
        );
    }

    fn action_with(
        &self,
        api: Runtime,
        ctx: &Action<'_>,
        page: &Page,
        dimension: &str,
        gesture: FluidClick,
    ) {
        if ctx.tag == BACK {
            crate::show_view_scoped(
                &ctx.player,
                ctx.world,
                self.site,
                0,
                self.opened,
                crate::ViewMode::GridSearch(&page.query),
                self.wired,
            );
            return;
        }
        let Some(index) = ctx.tag.checked_sub(EXTRACT).map(|index| index as usize) else {
            return;
        };
        let record = self.records.get(index);
        if index < catalogue::CAPACITY
            && !ctx.quick_move
            && let Some(shown) = record
            && shown.amount == 0
            && api
                .cursor
                .get(&ctx.player, api.matrix_kind, ctx.inventory)
                .is_some_and(|s| s.is_empty())
        {
            self.preview_fluid(api, ctx, shown);
            return;
        }
        if let Some(link) = self.wired {
            if index >= catalogue::CAPACITY {
                return;
            }
            let Some(cursor) = api.cursor.get(&ctx.player, api.matrix_kind, ctx.inventory) else {
                return;
            };
            if link.wireless() {
                charged_bucket::action(self, api, ctx, record, &cursor, gesture);
                return;
            }
            if cursor.is_empty() {
                if let Some(record) = record
                    && !combined_banks::withdraw(self, api, ctx, link, record, gesture)
                {
                    let _ = self.withdraw_linked_bucket(api, ctx, link, record, gesture);
                }
            } else if !ctx.quick_move {
                let source = ContainerSource::cursor_container(&cursor);
                self.linked_carried(api, ctx, link, source, record, gesture);
            }
            return;
        }
        if gesture.deposit_only() && record.is_none() {
            return;
        }
        if (gesture == FluidClick::Right || gesture.deposit_only())
            && let Some(shown) = record
        {
            let Some(live) = crate::graph(api, ctx.world, self.site)
                .ok()
                .and_then(|g| aggregate_network(api, ctx.world, &g))
            else {
                return;
            };
            if !live
                .iter()
                .any(|entry| entry.resource == shown.resource && entry.amount == shown.amount)
            {
                return;
            }
        }
        if index < catalogue::CAPACITY {
            let Some(cursor) = api.cursor.get(&ctx.player, api.matrix_kind, ctx.inventory) else {
                return;
            };
            if cursor.is_empty() && gesture.deposit_only() {
                return;
            }
            if !cursor.is_empty() {
                // Fabric tries the actual cursor first, even for Shift extraction.
                // Shift routes the result only when it uses a carried container.
                self.container_click(
                    api,
                    ctx,
                    record,
                    ContainerSource::cursor_container(&cursor),
                    gesture,
                );
                return;
            }
        }
        let Some(record) = record else { return };
        // Ordinary result slots identify the resource, not a fixed amount:
        // a network can grow from 999 to 1000 mB without reopening this view.
        // Only a typed half extraction needs the authenticated displayed amount.
        if gesture == FluidClick::Right && u64::from(gesture.available(record.amount)) < BUCKET {
            return;
        }
        if !security_manager::allowed(api, ctx.world, self.site, &ctx.player, Permission::Extract) {
            ctx.player.action_bar("No permission to extract resources");
            return;
        }
        // A carried bucket is the same paid gesture in the typed and legacy
        // result views. Only Shift changes the destination to inventory.
        let Some(carried) = ctx
            .player
            .with_entity_context(|_, entity| CarriedBucket::find(entity))
        else {
            return;
        };
        if let Some(bucket) = carried {
            self.container_click(
                api,
                ctx,
                Some(record),
                bucket.for_gesture(ctx.quick_move),
                gesture,
            );
            return;
        }
        let charge = self.opened.charge(
            &ctx.player,
            dimension,
            self.site,
            crate::wireless_energy::Cost::Extract,
        );
        if self.opened.wireless() && charge.is_none() {
            return;
        }
        if self
            .withdraw_network_bucket(api, ctx, &record.resource, charge.as_ref())
            .is_none()
        {
            ctx.player
                .action_bar("A whole bucket and an available inventory slot are required");
        }
    }
}

/// Bind one whole measure to the same source-side Controller and Transmitter
/// snapshots used by the existing linked withdrawal. Keep foreign providers
/// out of this menu transaction; they need their own admission contract.
fn linked_bucket_cells(
    api: Runtime,
    world: World<'_>,
    net: &Network,
    link: crate::bridge::WiredGrid,
    resource: &Resource,
    insert: bool,
    actor: &str,
) -> Option<Vec<BucketCell>> {
    let targets = BucketTargets::digital(storage_policy::targets(api, world, net, insert)?);
    let cells = if insert {
        let quote =
            targets.prepare_processing_return(world, net, resource, BUCKET as u32, actor, true)?;
        if u64::from(quote.accepted) != BUCKET {
            return None;
        }
        quote.cells
    } else {
        targets.prepare(world, resource, false, Some(actor))?
    };
    fence_linked_cells(world, link, cells)
}

fn external_bucket_witness(
    api: Runtime,
    world: World<'_>,
    endpoint: Endpoint,
    shown: &External,
) -> Option<BucketCell> {
    let site = crate::network::neighbor(endpoint.pos, endpoint.face)?;
    let before = world.entity_snapshot(site)?;
    let wiring = blocks::node(api.content, before.state)?;
    let policy = External::decode(&fastnbt::from_bytes(&before.nbt).ok()?)?;
    (wiring.role == Role::External
        && wiring.face == (endpoint.face ^ 1)
        && policy.can_extract
        && policy.enabled(world.has_neighbor_signal(site))
        && policy.extract_priority == shown.extract_priority)
        .then(|| BucketCell {
            site,
            replacement: before.nbt.clone(),
            before,
        })
}

/// Plan one whole owned fluid measure plus a plain bucket in released
/// extraction order. An admitted registered source can only pay when its real
/// sided quote is fresh; only a positive empty quote permits lower stock.
fn linked_network_bucket_cells(
    api: Runtime,
    world: World<'_>,
    net: &Network,
    link: crate::bridge::WiredGrid,
    resource: &Resource,
    actor: &str,
    allow_registered: bool,
) -> Option<(Vec<BucketCell>, Option<RegisteredBucketPayer>)> {
    let mut targets = BucketTargets::digital(
        storage_policy::targets(api, world, net, false)?
            .into_iter()
            .filter(|target| !target.is_interface())
            .collect(),
    );
    let physical = if allow_registered {
        targets.external = transfer::external_connections(world, net, false);
        PhysicalBucketProvider::LinkedRegistered
    } else {
        PhysicalBucketProvider::None
    };
    let blank = Stack::of("minecraft:bucket")?;
    let mut cells = targets.prepare(world, resource, false, Some(actor))?;
    let payer = match targets.pay_empty_bucket(api, world, &blank, actor, &mut cells, physical)? {
        NetworkBucketPayment::Cells => None,
        NetworkBucketPayment::Registered(payer) => Some(payer),
        NetworkBucketPayment::Native { .. } => return None,
    };
    Some((fence_linked_cells(world, link, cells)?, payer))
}

fn fence_linked_cells(
    world: World<'_>,
    link: crate::bridge::WiredGrid,
    mut cells: Vec<BucketCell>,
) -> Option<Vec<BucketCell>> {
    let guards = link.source_guards();
    if cells.len().checked_add(guards.len())? > moddedmc_api::abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS
    {
        return None;
    }
    for site in guards {
        let before = world.entity_snapshot(site)?;
        cells.push(BucketCell {
            site,
            replacement: before.nbt.clone(),
            before,
        });
    }
    Some(cells)
}

// Plan against the item owner's real capability. No fluid is published until
// the exact slot/cursor and every participating network cell can all commit.
pub(crate) struct ContainerMove {
    pub resource: Resource,
    fluid: item_fluid::Fluid,
    provider: Option<item_fluid::ItemFluid>,
    item: Stack,
    limit: u32,
    pub into_grid: bool,
}

/// Fabric's GridOperationsImpl caps a single insertion at one bucket; a half
/// extraction halves the live network amount before asking the container.
/// Storage is integral mB here, so never round fractional droplets upwards.
#[derive(Clone, Copy, Eq, PartialEq)]
pub(crate) enum FluidClick {
    Entire,
    Right,
    InsertEntire,
    InsertSingle,
}

impl FluidClick {
    pub(crate) fn from_catalogue(ctx: &GhostClick<'_>) -> Option<Self> {
        use moddedmc_api::abi::{MENU_CATALOGUE_INSERT_ENTIRE, MENU_CATALOGUE_INSERT_SINGLE};
        match ctx.button {
            0 => Some(Self::Entire),
            1 => Some(Self::Right),
            MENU_CATALOGUE_INSERT_ENTIRE | MENU_CATALOGUE_INSERT_SINGLE
                if ctx.kind == GhostClickKind::Pickup
                    && ctx.cursor.is_some()
                    && ctx.player_slot.is_none() =>
            {
                Some(if ctx.button == MENU_CATALOGUE_INSERT_ENTIRE {
                    Self::InsertEntire
                } else {
                    Self::InsertSingle
                })
            }
            _ => None,
        }
    }

    pub(crate) fn deposit_only(self) -> bool {
        matches!(self, Self::InsertEntire | Self::InsertSingle)
    }

    pub(crate) fn available(self, stored: u64) -> u32 {
        let amount = if self == Self::Right {
            stored / 2
        } else {
            stored
        };
        u32::try_from(amount).unwrap_or(u32::MAX)
    }

    fn insert_limit(self, offered: u32) -> u32 {
        if matches!(self, Self::Right | Self::InsertSingle) {
            offered.min(BUCKET as u32)
        } else {
            offered
        }
    }
}

impl ContainerMove {
    fn plain_bucket(&self) -> bool {
        self.provider.is_none() && self.resource.plain_bucket_fluid()
    }

    pub(crate) fn inspect(
        raw: &[u8],
        clicked: Option<&Record>,
        gesture: FluidClick,
    ) -> Option<Self> {
        let mut item = Stack::parse(raw)?;
        let stacked = item.count != 1;
        if stacked {
            // Player-slot and cursor insertion transform one real container at
            // a time; the untouched part remains at the original location.
            item = Stack::parse(&item.with_count(1)?)?;
        }
        let provider = item_fluid::for_item(&item.id);
        // The original screen bypasses extraction entirely while Command/Control is down.
        // A failed deposit must not turn into a withdrawal, even on the same fluid row.
        if gesture.deposit_only() {
            return Self::drain(item, provider, gesture);
        }
        if let Some(record) = clicked {
            let fluid = as_provider_fluid(&record.resource)?;
            let offered = gesture.available(record.amount);
            let fill = Self {
                resource: record.resource.clone(),
                fluid,
                provider,
                item,
                limit: offered,
                into_grid: false,
            };
            // The selected fluid wins if the cursor could accept it. A
            // compatible stacked cursor cannot hold the transformed variant;
            // like an unaffordable half, this refuses without draining instead.
            if fill
                .item_after(FluidClick::Entire.available(record.amount))
                .is_some()
            {
                return (!stacked && offered > 0 && fill.item_after(offered).is_some())
                    .then_some(fill);
            }
            return Self::drain(fill.item, provider, gesture);
        }
        Self::drain(item, provider, gesture)
    }

    fn drain(
        item: Stack,
        provider: Option<item_fluid::ItemFluid>,
        gesture: FluidClick,
    ) -> Option<Self> {
        let (fluid, limit) = if let Some(provider) = provider {
            // Fabric chooses the first extractable resource before applying the gesture limit.
            let (fluid, available, _) = provider.first_drain(&item.raw, u32::MAX)?;
            (fluid, gesture.insert_limit(available))
        } else {
            (as_provider_fluid(&from_bucket(&item)?)?, BUCKET as u32)
        };
        let resource = Resource {
            id: fluid.id.clone(),
            components: if fluid.components.is_empty() {
                Compound::new()
            } else {
                fastnbt::from_bytes(&fluid.components).ok()?
            },
        };
        resource.valid().then_some(Self {
            resource,
            fluid,
            provider,
            item,
            limit,
            into_grid: true,
        })
    }

    fn item_after(&self, wanted: u32) -> Option<(u32, Vec<u8>)> {
        if let Some(provider) = self.provider {
            let (amount, replacement) =
                provider.plan(&self.item.raw, &self.fluid, wanted, !self.into_grid)?;
            Stack::parse(&replacement).filter(|stack| stack.count == 1)?;
            return Some((amount, replacement));
        }
        if u64::from(wanted) < BUCKET {
            return None;
        }
        let result = if self.into_grid {
            from_bucket(&self.item)?;
            Stack::of("minecraft:bucket")?
        } else {
            let empty = Stack::of("minecraft:bucket")?;
            if !self.item.same_item(&empty) {
                return None;
            }
            Stack::of(&bucket_item(&self.resource)?)?
        };
        Some((BUCKET as u32, result.raw))
    }

    pub(crate) fn prepare<T>(
        &self,
        quote: impl Fn(u32) -> Option<(u32, T)>,
    ) -> Option<(u32, Vec<u8>, T)> {
        let (wanted, _) = self.item_after(self.limit)?;
        let (offered, mut cells) = quote(wanted)?;
        let (moved, result) = self.item_after(offered)?;
        if moved != offered {
            // The storage may have room for e.g. 493 mB, but a Pitcher can
            // only move 375. Re-plan that exact debit, not the larger quote.
            let (accepted, exact) = quote(moved)?;
            if accepted != moved {
                return None;
            }
            cells = exact;
        }
        Some((moved, result, cells))
    }
}

pub(crate) fn as_provider_fluid(resource: &Resource) -> Option<item_fluid::Fluid> {
    let sorted: std::collections::BTreeMap<_, _> = resource.components.iter().collect();
    Some(item_fluid::Fluid {
        id: resource.id.clone(),
        components: if sorted.is_empty() {
            Vec::new()
        } else {
            fastnbt::to_bytes(&sorted).ok()?
        },
    })
}

#[derive(Clone, Copy)]
pub(crate) struct ContainerSource<'a> {
    pub cursor: &'a [u8],
    pub physical: Option<(usize, &'a [u8])>,
    payment: ContainerPayment<'a>,
}

#[derive(Clone, Copy)]
enum ContainerPayment<'a> {
    Container,
    CarriedBucket {
        remaining: &'a [u8],
        to_inventory: bool,
    },
    // The bank edit has already reserved a bucket. The cursor or inventory
    // slot here is an empty result destination, not an input container.
    NetworkBucket,
}

pub(crate) struct CarriedBucket {
    index: usize,
    stack: Stack,
    remainder: Vec<u8>,
}

fn carried_bucket_slots() -> impl Iterator<Item = usize> {
    // Fabric scans the player container's normal slots before equipment.
    // A plain bucket can also be in the offhand, never in an armor slot.
    (0..36).chain(std::iter::once(40))
}

impl CarriedBucket {
    pub(crate) fn find(entity: Entity<'_>) -> Option<Self> {
        let empty = Stack::of("minecraft:bucket")?;
        let (index, stack) = carried_bucket_slots().find_map(|index| {
            let stack = Stack::parse(&entity.player_inventory_stack(index as u32)?)?;
            stack.same_item(&empty).then_some((index, stack))
        })?;
        let remainder = if stack.count == 1 {
            Vec::new()
        } else {
            stack.with_count(stack.count.checked_sub(1)?)?
        };
        Some(Self {
            index,
            stack,
            remainder,
        })
    }

    pub(crate) fn for_gesture(&self, to_inventory: bool) -> ContainerSource<'_> {
        ContainerSource {
            cursor: &[],
            physical: Some((self.index, &self.stack.raw)),
            payment: ContainerPayment::CarriedBucket {
                remaining: &self.remainder,
                to_inventory,
            },
        }
    }
}

impl<'a> ContainerSource<'a> {
    pub(crate) fn cursor_container(cursor: &'a [u8]) -> Self {
        Self {
            cursor,
            physical: None,
            payment: ContainerPayment::Container,
        }
    }

    fn network_result(cursor: &'a [u8], physical: Option<(usize, &'a [u8])>) -> Option<Self> {
        (cursor.is_empty() && physical.is_none_or(|(_, slot)| slot.is_empty())).then_some(Self {
            cursor,
            physical,
            payment: ContainerPayment::NetworkBucket,
        })
    }

    pub(crate) fn shift(ctx: &'a GhostClick<'a>) -> Option<Self> {
        let (GhostClickKind::QuickMove, Some(slot @ 0..=35), Some(raw)) =
            (ctx.kind, ctx.player_slot, ctx.stack)
        else {
            return None;
        };
        Some(Self {
            cursor: ctx.cursor.unwrap_or_default(),
            physical: Some((slot, raw)),
            payment: ContainerPayment::Container,
        })
    }

    pub(crate) fn movement(
        self,
        record: Option<&Record>,
        gesture: FluidClick,
    ) -> Option<ContainerMove> {
        if matches!(self.payment, ContainerPayment::NetworkBucket) {
            return None;
        }
        if matches!(self.payment, ContainerPayment::CarriedBucket { .. }) {
            if gesture.deposit_only() {
                return None;
            }
            let record = record?;
            bucket_item(&record.resource)?;
            if gesture == FluidClick::Right && u64::from(gesture.available(record.amount)) < BUCKET
            {
                return None;
            }
            return Some(ContainerMove {
                resource: record.resource.clone(),
                fluid: as_provider_fluid(&record.resource)?,
                provider: None,
                item: Stack::of("minecraft:bucket")?,
                limit: BUCKET as u32,
                into_grid: false,
            });
        }
        ContainerMove::inspect(self.observed(), record, gesture)
    }

    pub(crate) fn observed(self) -> &'a [u8] {
        self.physical.map_or(self.cursor, |(_, raw)| raw)
    }

    fn registered(self) -> bool {
        Stack::parse(self.observed()).is_some_and(|item| item_fluid::for_item(&item.id).is_some())
    }
}

impl Grid {
    pub(crate) fn catalogue_cells_owned(&self, api: Runtime, world: World<'_>) -> bool {
        if self.wired.is_some() {
            return true;
        }
        crate::graph(api, world, self.site)
            .is_ok_and(|net| !transfer::has_unplanned_external(world, &net))
    }

    pub(crate) fn depleted(&self, player: &Player<'_>, dimension: &str) -> bool {
        self.opened.discharged(player, dimension, self.site)
    }

    pub(crate) fn shift_container(&self, api: Runtime, ctx: &GhostClick<'_>) {
        let Some(source) = ContainerSource::shift(ctx) else {
            return;
        };
        let action = Action::click(ctx.player, ctx.world, ctx.inventory, 0, true);
        if let Some(link) = self.wired {
            if link.wireless() {
                charged_bucket::deposit(self, api, &action, source);
            } else {
                self.linked_carried(api, &action, link, source, None, FluidClick::Entire);
            }
        } else {
            self.container_click(api, &action, None, source, FluidClick::Entire);
        }
    }

    fn linked_carried(
        &self,
        api: Runtime,
        ctx: &Action<'_>,
        link: crate::bridge::WiredGrid,
        source: ContainerSource<'_>,
        shown: Option<&Record>,
        gesture: FluidClick,
    ) {
        if combined_banks::deposit(self, api, ctx, link, source, shown.is_some()) {
            return;
        }
        if source.registered() {
            let _ = self.exchange_linked_container(api, ctx, link, source, shown, gesture);
            return;
        }
        if containers::require_linked_catalogue_bucket_provider().is_ok()
            && self.exchange_linked_container(api, ctx, link, source, shown, gesture) != Some(false)
        {
            return;
        }
        if shown.is_some() || source.physical.is_some() {
            let _ = self.deposit_linked_bucket(api, ctx, link, source);
        }
    }

    // False means no provider was chosen and no gesture was consumed. A refused
    // or stale provider must never fall back to a different payment.
    fn exchange_linked_container(
        &self,
        api: Runtime,
        ctx: &Action<'_>,
        link: crate::bridge::WiredGrid,
        source: ContainerSource<'_>,
        shown: Option<&Record>,
        gesture: FluidClick,
    ) -> Option<bool> {
        if !matches!(source.payment, ContainerPayment::Container)
            || Stack::parse(source.observed())?.count != 1
        {
            return None;
        }
        let movement = source.movement(shown, gesture)?;
        let (plain, transfer) = if movement.plain_bucket() {
            (
                Some(containers::require_linked_catalogue_bucket_provider().ok()?),
                None,
            )
        } else {
            movement.provider?;
            (
                None,
                Some(containers::require_linked_catalogue_fluid_container().ok()?),
            )
        };
        let payer = match source.physical {
            Some((slot, item))
                if ctx.quick_move && source.cursor.is_empty() && movement.into_grid =>
            {
                LinkedFluidContainer::MainSlot(u8::try_from(slot).ok()?, item)
            }
            None if !ctx.quick_move => LinkedFluidContainer::Cursor,
            _ => return None,
        };
        let live = containers::require_linked_catalogue_fluid_provider().ok();
        let permission = if movement.into_grid {
            Permission::Insert
        } else {
            Permission::Extract
        };
        let paid = crate::bridge::with_wired_grid(
            api,
            ctx.world,
            self.site,
            Some(link),
            |remote, net, link| {
                if !security_manager::allowed(
                    api,
                    remote,
                    net.controller,
                    &ctx.player,
                    Permission::Open,
                ) || !security_manager::allowed(
                    api,
                    remote,
                    net.controller,
                    &ctx.player,
                    permission,
                ) {
                    return None;
                }
                if (gesture == FluidClick::Right || gesture.deposit_only())
                    && let Some(shown) = shown
                    && !aggregate_linked_catalogue(api, remote, net)?
                        .iter()
                        .any(|current| current == shown)
                {
                    return None;
                }
                let targets =
                    BucketTargets::linked_catalogue(api, remote, net, movement.into_grid, live)?;
                if plain.is_some() && targets.external.is_empty() {
                    return Some(None);
                }
                let (
                    amount,
                    _,
                    LinkedBankQuote {
                        mut cells,
                        tank: grouped,
                    },
                ) = movement.prepare(|offered| {
                    targets.prepare_linked(remote, live, &movement, offered, ctx.player.name())
                })?;
                if plain.is_some() && grouped.is_none() {
                    return Some(None);
                }
                let group = grouped.map(|group| {
                    cells.push(group.station);
                    (group.endpoint, group.before, group.amount)
                });
                let cells = fence_linked_cells(remote, link, cells)?;
                let participants = cells
                    .iter()
                    .map(|cell| Participant {
                        position: cell.site,
                        expected: &cell.before,
                        replacement: &cell.replacement,
                    })
                    .collect::<Vec<_>>();
                let view = CatalogueView {
                    player: &ctx.player,
                    menu: (api.matrix_kind, ctx.inventory),
                    cursor: source.cursor,
                };
                let settled = if let Some((endpoint, before, paid)) = &group {
                    let provider = LinkedFluidProvider {
                        target: (endpoint.pos, endpoint.face, before),
                        fluid: &movement.fluid,
                        amount: *paid,
                        insert: movement.into_grid,
                    };
                    if let Some(plain) = plain {
                        plain.exchange(remote, view, &participants, provider, payer)
                    } else {
                        live?.exchange(remote, view, &participants, provider, amount, payer)
                    }
                } else {
                    transfer?.exchange(
                        remote,
                        view,
                        &participants,
                        &movement.fluid,
                        amount,
                        !movement.into_grid,
                        payer,
                    )
                };
                settled.then_some(Some(amount))
            },
        )?;
        let Some(amount) = paid else {
            return Some(false);
        };
        ctx.player.action_bar(&if movement.into_grid {
            format!("Stored {amount} mB in fluid storage")
        } else {
            format!("Extracted {amount} mB from fluid storage")
        });
        let _ = catalogue::redraw_fluid(api, ctx.world, &ctx.player, ctx.inventory);
        Some(true)
    }

    fn container_click(
        &self,
        api: Runtime,
        ctx: &Action<'_>,
        record: Option<&Record>,
        source: ContainerSource<'_>,
        gesture: FluidClick,
    ) {
        let Some(movement) = source.movement(record, gesture) else {
            return;
        };
        let permission = if movement.into_grid {
            Permission::Insert
        } else {
            Permission::Extract
        };
        if !security_manager::allowed(api, ctx.world, self.site, &ctx.player, permission) {
            return;
        }
        let result = ctx.player.with_entity_context(|_, entity| {
            self.exchange_container(api, ctx, entity, source, &movement)
        });
        if let Some(Some(amount)) = result {
            ctx.player.action_bar(&if movement.into_grid {
                format!("Stored {amount} mB in fluid storage")
            } else {
                format!("Extracted {amount} mB from fluid storage")
            });
            let _ = catalogue::redraw_fluid(api, ctx.world, &ctx.player, ctx.inventory);
        }
    }

    fn exchange_container(
        &self,
        api: Runtime,
        ctx: &Action<'_>,
        entity: Entity<'_>,
        source: ContainerSource<'_>,
        movement: &ContainerMove,
    ) -> Option<u32> {
        let world = ctx.world;
        let charge = self.opened.charge(
            &ctx.player,
            world.dimension_id()?,
            self.site,
            if movement.into_grid {
                crate::wireless_energy::Cost::Insert
            } else {
                crate::wireless_energy::Cost::Extract
            },
        );
        if self.opened.wireless() && charge.is_none() {
            return None;
        }
        let net = crate::graph(api, world, self.site).ok()?;
        let targets = BucketTargets::network(api, world, &net, movement.into_grid)?;
        let (amount, replacement, cells) = movement.prepare(|amount| {
            if movement.into_grid {
                let quote = targets.prepare_processing_return(
                    world,
                    &net,
                    &movement.resource,
                    amount,
                    ctx.player.name(),
                    false,
                )?;
                Some((quote.accepted, quote.cells))
            } else {
                let quote = targets.prepare_amount(
                    world,
                    &movement.resource,
                    amount,
                    false,
                    Some(ctx.player.name()),
                )?;
                Some((quote.accepted, quote.cells))
            }
        })?;
        let cells: Vec<_> = cells
            .iter()
            .map(|cell| Participant {
                position: cell.site,
                expected: &cell.before,
                replacement: &cell.replacement,
            })
            .collect();
        settle_container_menu(
            api,
            ctx,
            entity,
            source,
            &replacement,
            &cells,
            charge.as_ref(),
        )?;
        Some(amount)
    }
}

/// Atomically publish one exact item transform with its authorized cell edits,
/// and any normal Wireless device debit. The selected slot always guards the
/// handled menu even when it does not supply either changed item.
pub(crate) fn settle_container_menu(
    api: Runtime,
    ctx: &Action<'_>,
    entity: Entity<'_>,
    source: ContainerSource<'_>,
    replacement: &[u8],
    cells: &[Participant<'_>],
    charge: Option<&crate::wireless_energy::Charge>,
) -> Option<()> {
    let world = ctx.world;
    let snapshot = player_transactions::require_archive_transfers()
        .ok()?
        .snapshot(entity)?;
    let charge = charge.map(|charge| SlotEdit {
        slot: charge.slot,
        expected: &charge.before,
        replacement: &charge.after,
    });
    let stacked = stacked_remainder(
        api,
        &snapshot,
        source,
        replacement,
        charge.as_ref().map(|edit| edit.slot),
    )?;
    let (mut slots, cursor_after) =
        container_menu_edits(&snapshot, source, replacement, charge, stacked.as_ref())?;
    let overflow = stacked.as_ref().is_some_and(StackedRemainder::drops);
    if overflow {
        fence_overflow_inventory(&snapshot, &mut slots)?;
    }
    let dropped = [replacement];
    let edit = moddedmc_api::multi_entity_cas::MenuEdit {
        menu: (api.matrix_kind, ctx.inventory),
        selected: snapshot.selected,
        cursor: StackEdit {
            expected: source.cursor,
            replacement: cursor_after,
        },
        slots: &slots,
        cells,
        archive: None,
        drops: if overflow { &dropped } else { &[] },
    };
    let settled = if overflow {
        moddedmc_api::multi_entity_cas::require_catalogue_overflow()
            .ok()?
            .compare(world, entity, edit)
    } else {
        let settlement = if catalogue::typed_fluids(ctx.inventory) {
            moddedmc_api::multi_entity_cas::require_catalogue_menu()
        } else {
            moddedmc_api::multi_entity_cas::require_menu()
        }
        .ok()?;
        settlement.compare(world, entity, edit)
    };
    if !settled {
        ctx.player
            .action_bar("Fluid transfer not committed; no fluid or container was spent");
    }
    settled.then_some(())
}

/// The carried device owns the storage and the FE inside its physical stack.
pub(crate) fn settle_held_container_menu(
    api: Runtime,
    ctx: &Action<'_>,
    entity: Entity<'_>,
    source: ContainerSource<'_>,
    replacement: &[u8],
    device: SlotEdit<'_>,
) -> Option<()> {
    let snapshot = player_transactions::require_archive_transfers()
        .ok()?
        .snapshot(entity)?;
    let stacked = stacked_remainder(api, &snapshot, source, replacement, Some(device.slot))?;
    let (mut slots, cursor_after) = container_menu_edits(
        &snapshot,
        source,
        replacement,
        Some(device),
        stacked.as_ref(),
    )?;
    let menu = (api.matrix_kind, ctx.inventory);
    let cursor = StackEdit {
        expected: source.cursor,
        replacement: cursor_after,
    };
    if stacked.as_ref().is_some_and(StackedRemainder::drops) {
        fence_overflow_inventory(&snapshot, &mut slots)?;
        return moddedmc_api::multi_entity_cas::require_catalogue_overflow()
            .ok()?
            .compare(
                ctx.world,
                entity,
                moddedmc_api::multi_entity_cas::MenuEdit {
                    menu,
                    selected: snapshot.selected,
                    cursor,
                    slots: &slots,
                    cells: &[],
                    archive: None,
                    drops: &[replacement],
                },
            )
            .then_some(());
    }
    moddedmc_api::multi_entity_cas::require_menu_player()
        .ok()?
        .compare(
            ctx.world,
            entity,
            moddedmc_api::multi_entity_cas::PlayerMenuEdit {
                menu,
                selected: snapshot.selected,
                cursor,
                slots: &slots,
            },
        )
        .then_some(())
}

/// A ground remainder is valid only while all possible inventory destinations
/// still match the snapshot that found no room. Never add armor or a second copy
/// of a source, device, or selected-slot guard.
fn fence_overflow_inventory<'a>(
    snapshot: &'a player_transactions::InventorySnapshot,
    guards: &mut Vec<SlotEdit<'a>>,
) -> Option<()> {
    for (slot, raw) in snapshot.slots.get(..36)?.iter().enumerate() {
        let slot = slot as u32;
        if !guards.iter().any(|guard| guard.slot == slot) {
            guards.push(SlotEdit {
                slot,
                expected: raw,
                replacement: raw,
            });
        }
    }
    Some(())
}

struct StackedRemainder {
    original_slot: Vec<u8>,
    result: Option<player_storage::Edit>,
}

impl StackedRemainder {
    fn drops(&self) -> bool {
        self.result.is_none()
    }
}

fn stacked_remainder(
    api: Runtime,
    snapshot: &player_transactions::InventorySnapshot,
    source: ContainerSource<'_>,
    replacement: &[u8],
    device_slot: Option<u32>,
) -> Option<Option<StackedRemainder>> {
    if !matches!(source.payment, ContainerPayment::Container) {
        return Some(None);
    }
    let original = Stack::parse(source.observed())?;
    if original.count == 1 {
        return Some(None);
    }
    let result = Stack::parse(replacement).filter(|stack| stack.count == 1)?;
    let limit = api.stacks.info(replacement)?.max_count;
    let inventory: Vec<_> = snapshot
        .slots
        .get(..36)?
        .iter()
        .enumerate()
        .map(|(slot, raw)| {
            if source.physical.is_some_and(|(origin, _)| origin == slot)
                || device_slot == Some(slot as u32)
            {
                // A present but empty byte image is neither an empty destination
                // nor a merge match. These two participants have separate writes.
                Some(Vec::new())
            } else {
                (!raw.is_empty()).then(|| raw.clone())
            }
        })
        .collect();
    if limit == 0 {
        return None;
    }
    let result = match player_storage::plan_up_to(&inventory, &result, limit) {
        Some((mut edits, 1)) if edits.len() == 1 => edits.pop(),
        Some(_) => return None,
        None => None,
    };
    Some(Some(StackedRemainder {
        original_slot: original.with_count(original.count.checked_sub(1)?)?,
        result,
    }))
}

fn container_menu_edits<'a>(
    snapshot: &'a player_transactions::InventorySnapshot,
    source: ContainerSource<'a>,
    replacement: &'a [u8],
    device: Option<SlotEdit<'a>>,
    stacked: Option<&'a StackedRemainder>,
) -> Option<(Vec<SlotEdit<'a>>, &'a [u8])> {
    let selected = usize::from(snapshot.selected);
    if source.cursor != snapshot.cursor.as_slice() {
        return None;
    }
    let mut slots = vec![SlotEdit {
        slot: selected as u32,
        expected: snapshot.slots.get(selected)?,
        replacement: snapshot.slots.get(selected)?,
    }];
    let mut set = |i: usize, before: &'a [u8], after: &'a [u8]| {
        let edit = SlotEdit {
            slot: i as u32,
            expected: before,
            replacement: after,
        };
        if i == selected {
            slots[0] = edit;
        } else {
            slots.push(edit);
        }
    };
    let cursor_after = if let Some((index, raw)) = source.physical {
        let saved = snapshot.slots.get(index)?;
        if raw != saved.as_slice() {
            return None;
        }
        let (source_after, output, cursor) = if let ContainerPayment::CarriedBucket {
            remaining,
            to_inventory,
        } = source.payment
        {
            if !source.cursor.is_empty() {
                return None;
            }
            if to_inventory {
                // Simulate consuming one empty before offering the whole filled
                // variant. A full inventory still fits when that frees its slot.
                let dest = snapshot.slots[..36]
                    .iter()
                    .enumerate()
                    .position(|(i, raw)| {
                        if i == index {
                            remaining.is_empty()
                        } else {
                            raw.is_empty()
                        }
                    })?;
                if dest == index {
                    (replacement, None, source.cursor)
                } else {
                    (remaining, Some(dest), source.cursor)
                }
            } else {
                (remaining, None, replacement)
            }
        } else {
            (
                stacked.map_or(replacement, |plan| plan.original_slot.as_slice()),
                None,
                source.cursor,
            )
        };
        set(index, saved, source_after);
        if let Some(dest) = output {
            set(dest, &snapshot.slots[dest], replacement);
        }
        cursor
    } else {
        stacked.map_or(replacement, |plan| plan.original_slot.as_slice())
    };
    if let Some(output) = stacked.and_then(|plan| plan.result.as_ref()) {
        set(output.slot as usize, &output.before, &output.after);
    }
    if let Some(device) = device {
        if source
            .physical
            .is_some_and(|(index, _)| index == device.slot as usize)
        {
            return None;
        }
        if device.slot as usize == selected {
            slots[0] = device;
        } else {
            slots.push(device);
        }
    }
    Some((slots, cursor_after))
}

impl Record {
    pub fn icon(&self) -> Option<Vec<u8>> {
        let icon = bucket_item(&self.resource);
        let sample = Stack::of(icon.as_deref().unwrap_or("minecraft:bucket"))?;
        // Distinguish exact scalar variants that share the same bucket icon.
        let variants = self
            .resource
            .components
            .iter()
            .filter_map(|(key, value)| {
                let Value::String(value) = value else {
                    return None;
                };
                (key.len() <= 24
                    && value.len() <= 24
                    && key
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"_:.-".contains(&b))
                    && value
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"_:.-".contains(&b)))
                .then_some((key.as_str(), value.as_str()))
            })
            .collect::<std::collections::BTreeMap<_, _>>();
        let mut name = self.resource.id.clone();
        if !variants.is_empty() {
            let summary = variants
                .iter()
                .take(3)
                .map(|(key, value)| format!("{key}={value}"))
                .collect::<Vec<_>>()
                .join(", ");
            name.push_str(&format!(" [{summary}]"));
        }
        decorated(
            &sample,
            Some(&if self.amount == 0 {
                format!("{name}: Craftable")
            } else {
                format!("{name}: {} mB", self.amount)
            }),
            &[],
            self.amount == 0,
        )
    }
}
