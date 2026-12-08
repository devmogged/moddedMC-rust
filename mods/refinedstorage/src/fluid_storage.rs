//! Fluid resources are not item stacks. Store exact IDs and components,
//! measured in mB (one Fabric bucket = 1000 mB after native conversion).
use crate::{
    NEXT_SESSION, OPERATIONS, Runtime, SESSION_TTL, Stack, blocks, decorated,
    disk::{Disk, Drive, Tier},
    network::{Network, Role},
    security_manager::{self, Permission},
    settings::Compound,
    stack::{Direction, Sort},
    storage_policy,
    transfer::{self, Endpoint, External},
};
use fastnbt::Value;
use moddedmc_api::{
    Player, Pos,
    content::{EntitySnapshot, World},
    entities::Entity,
    interaction::UseBlock,
    inventory_menu::{Access, Action, ActionSlots, Control},
    multi_entity_cas::Participant,
    player_transactions::SlotEdit,
    services::{fluid_handlers, item_fluid},
};
use std::{
    borrow::Cow,
    cmp::Reverse,
    collections::HashMap,
    sync::{LazyLock, Mutex, atomic::Ordering},
};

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
const PREVIOUS: u64 = 1902;
const NEXT: u64 = 1903;
const SORT_TYPE: u64 = 1904;
const SORT_DIRECTION: u64 = 1905;
const VIEW_TYPE: u64 = 1906;
const EXTRACT: u64 = 1910;
const PAGE: usize = 45;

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

pub(crate) struct BucketTargets {
    digital: Vec<storage_policy::Target>,
    external: Vec<(Endpoint, External)>,
}

impl BucketTargets {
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
            external: transfer::external_connections(world, net),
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
        enum Target<'a> {
            Digital(&'a storage_policy::Target),
            External(Endpoint, &'a External),
        }
        let mut targets: Vec<_> =
            self.digital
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
                    (policy.priority, Target::External(*endpoint, policy))
                }))
                .collect();
        targets.sort_by_key(|(priority, _)| Reverse(*priority));

        let mut remaining = BUCKET;
        let mut cells: Vec<BucketCell> = Vec::new();
        for (_, target) in targets {
            let site = match &target {
                Target::Digital(target) => target.site,
                Target::External(endpoint, _) => endpoint.pos,
            };
            if cells.iter().any(|cell| cell.site == site) {
                continue;
            }
            let edit = match target {
                Target::Digital(target) => target
                    .prepare_fluid_move_as(world, resource, remaining, insert, actor)
                    .map(|(before, replacement, (accepted, _))| (before, replacement, accepted)),
                Target::External(endpoint, policy) => {
                    if !(if insert {
                        policy.can_insert
                    } else {
                        policy.can_extract
                    }) || !policy.allows_fluid(resource)
                    {
                        continue;
                    }
                    prepare_external(
                        world,
                        endpoint,
                        resource,
                        u32::try_from(remaining).ok()?,
                        insert,
                    )
                }
            };
            let Some((before, replacement, accepted)) = edit else {
                continue;
            };
            if cells.len() == moddedmc_api::abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS {
                return None;
            }
            remaining = remaining.checked_sub(accepted)?;
            cells.push(BucketCell {
                site,
                before,
                replacement,
            });
            if remaining == 0 {
                return Some(cells);
            }
        }
        None
    }
}

fn external_tanks(world: World<'_>, endpoint: Endpoint) -> Option<Vec<item_fluid::Tank>> {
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

fn prepare_external(
    world: World<'_>,
    endpoint: Endpoint,
    resource: &Resource,
    amount: u32,
    insert: bool,
) -> Option<(EntitySnapshot, Vec<u8>, u64)> {
    // Bucket representations have the default fluid component patch.
    if !resource.components.is_empty() {
        return None;
    }
    let before = world.entity_snapshot(endpoint.pos)?;
    let handlers = fluid_handlers::require().ok()?;
    let Endpoint { pos, face } = endpoint;
    let accepted = if insert {
        handlers.insert(world, pos, face, &resource.id, amount, true)
    } else {
        handlers.extract(world, pos, face, &resource.id, amount, true)
    };
    if accepted == 0 || accepted > amount {
        return None;
    }
    let fluid = item_fluid::Fluid {
        id: resource.id.clone(),
        components: Vec::new(),
    };
    let replacement = moddedmc_api::fluid_world::require_provider_plans()
        .ok()?
        .plan(world, (pos, face, &before), &fluid, accepted, insert)?;
    Some((before, replacement, u64::from(accepted)))
}

/// Replace one plain bucket and every affected cell in one durable transaction.
/// A stack of empty buckets needs a separate free slot for the filled bucket.
#[allow(clippy::too_many_arguments)]
fn swap_bucket(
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

#[derive(Clone)]
struct View {
    owner: String,
    dimension: String,
    site: Pos,
    incarnation: u64,
    state: u32,
    opened: crate::Opened,
    page: usize,
    records: Vec<Record>,
    expires: u64,
}
static VIEWS: LazyLock<Mutex<HashMap<u64, View>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

fn aggregate(api: Runtime, world: World<'_>, site: Pos) -> Option<Vec<Record>> {
    let net = crate::graph(api, world, site).ok()?;
    aggregate_network(api, world, &net)
}

fn aggregate_network(
    api: Runtime,
    world: World<'_>,
    net: &crate::network::Network,
) -> Option<Vec<Record>> {
    let targets = BucketTargets::network(api, world, net, false)?;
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
    for (endpoint, policy) in targets.external {
        if !policy.can_extract || world.entity_snapshot(endpoint.pos).is_none() {
            continue;
        }
        for tank in external_tanks(world, endpoint).unwrap_or_default() {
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
            if resource.valid() && policy.allows_fluid(&resource) {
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

fn sort_records(
    records: &mut [Record],
    sort: Sort,
    direction: Direction,
    history: &[Tracked],
    registry_id: impl Fn(&str) -> Option<u32>,
) {
    let key = |record: &Record| {
        let primary = match sort {
            Sort::Quantity => record.amount,
            Sort::LastModified => history
                .iter()
                .filter(|entry| entry.resource == record.resource)
                .map(|entry| entry.time)
                .max()
                .unwrap_or(0),
            Sort::Id => registry_id(&record.resource.id).map_or(0, |id| u64::from(id) + 1),
            Sort::Name => 0,
        };
        let name = record
            .resource
            .id
            .split_once(':')
            .map_or(record.resource.id.as_str(), |(_, path)| path);
        (primary, name.to_owned(), record.resource.id.clone())
    };
    match direction {
        Direction::Ascending => records.sort_by_cached_key(key),
        Direction::Descending => {
            records.sort_by_cached_key(|record| std::cmp::Reverse(key(record)))
        }
    }
}

pub(crate) fn amount(
    api: Runtime,
    world: World<'_>,
    site: Pos,
    resource: &Resource,
    fuzzy: bool,
) -> Option<u64> {
    let net = crate::graph(api, world, site).ok()?;
    network_amount(api, world, &net, resource, fuzzy)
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

/// Shared whole-bucket withdrawal for wired grids and storage monitors.
/// A partial fluid cell or a missing player bucket must not lose resources.
pub(crate) fn withdraw_bucket(
    api: Runtime,
    world: World<'_>,
    site: Pos,
    player: &Player<'_>,
    resource: &Resource,
) -> bool {
    withdraw_bucket_charged(api, world, site, player, resource, None)
}

fn withdraw_bucket_charged(
    api: Runtime,
    world: World<'_>,
    site: Pos,
    player: &Player<'_>,
    resource: &Resource,
    charge: Option<&crate::wireless_energy::Charge>,
) -> bool {
    if !security_manager::allowed(api, world, site, player, Permission::Extract) {
        return false;
    }
    let Some(filled) = bucket_item(resource).as_deref().and_then(Stack::of) else {
        return false;
    };
    let Some(empty) = Stack::of("minecraft:bucket") else {
        return false;
    };
    let Ok(net) = crate::graph(api, world, site) else {
        return false;
    };
    let Some(targets) = BucketTargets::network(api, world, &net, false) else {
        return false;
    };
    player
        .with_entity_context(|_, entity| {
            let Some((slot, bucket)) = (0..36)
                .filter_map(|slot| {
                    Some((slot, Stack::parse(&entity.player_inventory_stack(slot)?)?))
                })
                .find(|(_, bucket)| bucket.same_item(&empty))
            else {
                return false;
            };
            let Some(cells) = targets.prepare(world, resource, false, Some(player.name())) else {
                return false;
            };
            swap_bucket(api, world, entity, slot, &bucket, &filled, &cells, charge)
        })
        .unwrap_or(false)
}

pub fn show(
    api: Runtime,
    world: World<'_>,
    site: Pos,
    player: &Player<'_>,
    page: usize,
    opened: crate::Opened,
) -> bool {
    let Some(dimension) = world.dimension_id() else {
        return false;
    };
    let Some(owner) = security_manager::player_uuid(player) else {
        return false;
    };
    if !(if opened.wireless() {
        !opened.monitor()
            && crate::wireless_access(api, world, player, site)
            && opened.valid(player, dimension, site)
    } else {
        crate::within_reach(player, dimension, site)
    }) || !security_manager::allowed(api, world, site, player, Permission::Open)
    {
        return false;
    }
    let Some(snapshot) = world.entity_snapshot(site) else {
        return false;
    };
    if !blocks::node(api.content, snapshot.state).is_some_and(|node| {
        if opened.wireless() {
            node.role == Role::Controller
        } else {
            matches!(node.role, Role::Grid | Role::CraftingGrid)
        }
    }) {
        return false;
    }
    let Some(mut records) = aggregate(api, world, site) else {
        return false;
    };
    let preferences = crate::grid_preferences::get(world, player);
    // No fluid crafting patterns are implemented yet.
    records.retain(|_| preferences.view.accepts(false));
    let mut history = Vec::new();
    if preferences.sort == Sort::LastModified {
        let Ok(net) = crate::graph(api, world, site) else {
            return false;
        };
        let Some(targets) = storage_policy::targets(api, world, &net, true) else {
            return false;
        };
        for target in targets {
            let Some(entries) = target.fluid_tracked(world) else {
                return false;
            };
            history.extend(entries);
        }
    }
    sort_records(
        &mut records,
        preferences.sort,
        preferences.direction,
        &history,
        |fluid| api.fluid_registry.registry_id(fluid),
    );
    let pages = records.len().max(1).div_ceil(PAGE);
    let page = page.min(pages - 1);
    let mut slots = vec![None; 54];
    let mut controls = Vec::new();
    for (i, record) in records.iter().skip(page * PAGE).take(PAGE).enumerate() {
        let icon = bucket_item(&record.resource);
        slots[i] = Stack::of(icon.as_deref().unwrap_or("minecraft:bucket")).and_then(|sample| {
            decorated(
                &sample,
                Some(&format!("{}: {} mB", record.resource.id, record.amount)),
                &[],
                false,
            )
        });
        controls.push(Control {
            slot: i as u8,
            tag: EXTRACT + i as u64,
        });
    }
    slots[49] = Stack::of("minecraft:chest")
        .and_then(|sample| decorated(&sample, Some("Back to items"), &[], false));
    controls.push(Control {
        slot: 49,
        tag: BACK,
    });
    for (slot, tag, icon, label) in [
        (
            50,
            VIEW_TYPE,
            preferences.view.icon(),
            preferences.view.name(),
        ),
        (
            51,
            SORT_TYPE,
            preferences.sort.icon(),
            preferences.sort.name(),
        ),
        (
            52,
            SORT_DIRECTION,
            preferences.direction.icon(),
            preferences.direction.name(),
        ),
    ] {
        slots[slot] =
            Stack::of(icon).and_then(|sample| decorated(&sample, Some(label), &[], false));
        controls.push(Control {
            slot: slot as u8,
            tag,
        });
    }
    if page > 0 {
        slots[45] = crate::indicator("minecraft:arrow");
        controls.push(Control {
            slot: 45,
            tag: PREVIOUS,
        });
    }
    if page + 1 < pages {
        slots[53] = crate::indicator("minecraft:arrow");
        controls.push(Control {
            slot: 53,
            tag: NEXT,
        });
    }
    let id = NEXT_SESSION.fetch_add(1, Ordering::Relaxed);
    let now = moddedmc_api::tick_count();
    let Ok(mut views) = VIEWS.lock() else {
        return false;
    };
    views.retain(|_, view| view.owner != owner && view.expires >= now);
    views.insert(
        id,
        View {
            owner,
            dimension: dimension.into(),
            site,
            incarnation: snapshot.incarnation,
            state: snapshot.state,
            opened,
            page,
            records,
            expires: now.saturating_add(SESSION_TTL),
        },
    );
    drop(views);
    let opened = api.menus.open(
        player,
        api.kind,
        id,
        &format!("Fluid storage - page {} / {}", page + 1, pages),
        ActionSlots {
            world,
            access: &[Access {
                take: false,
                insert: false,
            }; 54],
            controls: &controls,
        },
        || Some(slots),
    );
    if !opened && let Ok(mut views) = VIEWS.lock() {
        views.remove(&id);
    }
    opened
}

pub fn action(api: Runtime, ctx: &Action<'_>) -> bool {
    let Some(view) = VIEWS
        .lock()
        .ok()
        .and_then(|views| views.get(&ctx.inventory).cloned())
    else {
        return false;
    };
    let Ok(_guard) = OPERATIONS.lock() else {
        return true;
    };
    if moddedmc_api::tick_count() > view.expires
        || security_manager::player_uuid(&ctx.player).as_deref() != Some(&view.owner)
        || !(if view.opened.wireless() {
            crate::wireless_access(api, ctx.world, &ctx.player, view.site)
                && view.opened.valid(&ctx.player, &view.dimension, view.site)
        } else {
            crate::within_reach(&ctx.player, &view.dimension, view.site)
        })
        || !ctx
            .world
            .entity_snapshot(view.site)
            .is_some_and(|snapshot| {
                snapshot.incarnation == view.incarnation
                    && crate::blocks::same_view_state(api.content, view.state, snapshot.state)
            })
        || !security_manager::allowed(api, ctx.world, view.site, &ctx.player, Permission::Open)
    {
        return true;
    }
    match ctx.tag {
        SORT_TYPE | SORT_DIRECTION | VIEW_TYPE => {
            if !crate::grid_preferences::update(ctx.world, &ctx.player, |prefs| match ctx.tag {
                SORT_TYPE => prefs.sort = prefs.sort.toggle(),
                SORT_DIRECTION => prefs.direction = prefs.direction.toggle(),
                _ => prefs.view = prefs.view.toggle(),
            }) {
                ctx.player.action_bar("Grid preference could not be saved");
            }
            let _ = show(api, ctx.world, view.site, &ctx.player, 0, view.opened);
        }
        BACK => {
            let _ = crate::show(&ctx.player, ctx.world, view.site, 0, view.opened);
        }
        PREVIOUS => {
            let _ = show(
                api,
                ctx.world,
                view.site,
                &ctx.player,
                view.page.saturating_sub(1),
                view.opened,
            );
        }
        NEXT => {
            let _ = show(
                api,
                ctx.world,
                view.site,
                &ctx.player,
                view.page + 1,
                view.opened,
            );
        }
        tag if (EXTRACT..EXTRACT + PAGE as u64).contains(&tag) => {
            if !security_manager::allowed(
                api,
                ctx.world,
                view.site,
                &ctx.player,
                Permission::Extract,
            ) {
                ctx.player.action_bar("No permission to extract resources");
                return true;
            }
            let Some(record) = view
                .records
                .get(view.page * PAGE + (tag - EXTRACT) as usize)
            else {
                return true;
            };
            let charge = view.opened.charge(
                &ctx.player,
                &view.dimension,
                view.site,
                crate::wireless_energy::Cost::Extract,
            );
            if view.opened.wireless() && charge.is_none() {
                return true;
            }
            let success = withdraw_bucket_charged(
                api,
                ctx.world,
                view.site,
                &ctx.player,
                &record.resource,
                charge.as_ref(),
            );
            if success {
                ctx.player
                    .action_bar("Extracted 1000 mB from fluid storage");
                let _ = show(
                    api,
                    ctx.world,
                    view.site,
                    &ctx.player,
                    view.page,
                    view.opened,
                );
            } else {
                ctx.player
                    .action_bar("A whole bucket and an available inventory slot are required");
            }
        }
        _ => {}
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        Stack,
        disk::{self, Tier},
    };

    #[test]
    fn registry_sort_resolves_live_fluid_ids_instead_of_bucket_or_name_order() {
        let mut records = ["minecraft:lava", "minecraft:water", "test:unknown"].map(|id| Record {
            resource: Resource::vanilla(id),
            amount: BUCKET,
        });
        let lookup = |id: &str| match id {
            "minecraft:water" => Some(0),
            "minecraft:lava" => Some(4),
            _ => None,
        };
        sort_records(&mut records, Sort::Id, Direction::Ascending, &[], lookup);
        assert_eq!(
            records.each_ref().map(|r| r.resource.id.as_str()),
            ["test:unknown", "minecraft:water", "minecraft:lava"]
        );
        sort_records(&mut records, Sort::Id, Direction::Descending, &[], lookup);
        assert_eq!(
            records.each_ref().map(|r| r.resource.id.as_str()),
            ["minecraft:lava", "minecraft:water", "test:unknown"]
        );
        sort_records(&mut records, Sort::Name, Direction::Ascending, &[], |_| {
            panic!("name sort does not query IDs")
        });
        assert_eq!(
            records.each_ref().map(|r| r.resource.id.as_str()),
            ["minecraft:lava", "test:unknown", "minecraft:water"]
        );
    }

    #[test]
    fn mixed_drive_separates_item_and_fluid_capacity_and_roundtrips() {
        let mut drive = Drive::default();
        assert!(drive.install(Disk::empty(Tier::OneK)));
        assert!(drive.install(Disk::empty(Tier::Fluid64)));
        assert!(drive.install(Disk::empty(Tier::Fluid256)));
        let water = Resource::vanilla("minecraft:water");
        let lava = Resource::vanilla("minecraft:lava");
        assert_eq!(
            change_drive(&mut drive, &water, 65 * BUCKET, true, Some(("alice", 10))),
            65 * BUCKET
        );
        assert_eq!(
            change_drive(&mut drive, &lava, 257 * BUCKET, true, None),
            255 * BUCKET
        );
        assert_eq!(drive.fluid_capacity(), 320 * BUCKET);
        assert_eq!(drive.fluid_used(), 320 * BUCKET);
        assert_eq!(drive.capacity(), 1024);
        let stone = Stack::of("minecraft:stone").unwrap();
        assert_eq!(drive.insert(&stone, 2000), 1024);
        let mut root = Compound::new();
        drive.encode(&mut root).unwrap();
        let mut drive = Drive::decode(&root).unwrap();
        assert_eq!(
            change_drive(&mut drive, &water, 1000, false, Some(("bob", 20))),
            1000
        );
        let disk = drive.eject(1).unwrap();
        let bytes = disk::cartridge_item(&disk).unwrap();
        let restored = disk::load_cartridge(&Stack::parse(&bytes).unwrap()).unwrap();
        assert_eq!(restored.tier, Tier::Fluid64);
        assert_eq!(restored.fluids[0].amount, 63 * BUCKET);
        assert_eq!(restored.fluid_tracked[0].actor, "bob");
        assert_eq!(restored.fluid_tracked[0].time, 20);
        assert_eq!(drive.used(), 1024);
    }
}
