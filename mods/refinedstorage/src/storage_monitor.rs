//! Released Storage Monitor settings, front-face attack and exact transfers.
use crate::{
    Runtime,
    autocrafting::Resource as CraftResource,
    fluid_storage::{self, Resource},
    disk, graph,
    network::{Network, Role},
    network_insert_debit, player_storage,
    security_manager::{self, Permission},
    settings::{self, Compound, Settings},
    stack::Stack,
    storage_policy::{self, Access, Redstone},
};
use fastnbt::Value;
use moddedmc_api::{
    Player, Pos,
    content::World,
    effects::SOUND_PLAYERS,
    interaction::{BlockAttackStart, UseBlock},
};
use std::{
    collections::HashMap,
    hash::{BuildHasher, RandomState},
    sync::{
        LazyLock, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

const KEY: &str = "refinedstorage_storage_monitor";
pub const WITHDRAW_STACK: u64 = 1800;
pub const WITHDRAW_ONE: u64 = 1801;
pub const FUZZY: u64 = 1802;
pub const REDSTONE: u64 = 1803;
pub const RESOURCE_TYPE: u64 = 1804;
const REPEAT_DELAY: Duration = Duration::from_millis(500);
const CRAFT_DELAY: Duration = Duration::from_millis(250);

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
struct MonitorKey {
    dimension: &'static str,
    site: Pos,
    incarnation: u64,
}

impl MonitorKey {
    fn at(world: World<'_>, site: Pos) -> Option<Self> {
        Some(Self {
            dimension: world.dimension_id()?,
            site,
            incarnation: world.entity_snapshot(site)?.incarnation,
        })
    }
}

#[derive(Default)]
struct ExtractTracker(HashMap<MonitorKey, Instant>);

impl ExtractTracker {
    fn recent(&mut self, key: MonitorKey, now: Instant) -> bool {
        self.0
            .retain(|_, time| now.saturating_duration_since(*time) <= CRAFT_DELAY);
        self.0.contains_key(&key)
    }

    fn record(&mut self, key: MonitorKey, now: Instant) {
        self.recent(key, now);
        self.0.insert(key, now);
    }
}

static EXTRACTS: LazyLock<Mutex<ExtractTracker>> =
    LazyLock::new(|| Mutex::new(ExtractTracker::default()));

fn record_extraction(world: World<'_>, site: Pos) {
    if let Some(key) = MonitorKey::at(world, site)
        && let Ok(mut tracker) = EXTRACTS.lock()
    {
        tracker.record(key, Instant::now());
    }
}

#[derive(Clone, Debug, Hash, PartialEq, Eq)]
struct TrackKey {
    dimension: &'static str,
    site: Pos,
    incarnation: u64,
    player: String,
}

#[derive(Default)]
struct InsertTracker {
    entries: HashMap<TrackKey, (Instant, Stack)>,
}

impl InsertTracker {
    fn expire(&mut self, now: Instant) {
        self.entries
            .retain(|_, (time, _)| now.saturating_duration_since(*time) <= REPEAT_DELAY);
    }

    fn record(&mut self, key: TrackKey, item: &Stack, now: Instant) {
        self.expire(now);
        self.entries.insert(key, (now, item.clone()));
    }

    fn recent(&mut self, key: &TrackKey, now: Instant) -> Option<Stack> {
        self.expire(now);
        self.entries.get(key).map(|(_, item)| item.clone())
    }
}

static INSERTS: LazyLock<Mutex<InsertTracker>> =
    LazyLock::new(|| Mutex::new(InsertTracker::default()));

fn track_key(world: World<'_>, site: Pos, player: &Player<'_>) -> Option<TrackKey> {
    Some(TrackKey {
        dimension: world.dimension_id()?,
        site,
        incarnation: world.entity_snapshot(site)?.incarnation,
        player: security_manager::player_uuid(player)?,
    })
}

fn remember(ctx: &UseBlock<'_>, player: &Player<'_>, item: &Stack) {
    if let Some(key) = track_key(ctx.world, ctx.position, player)
        && let Ok(mut tracker) = INSERTS.lock()
    {
        tracker.record(key, item, Instant::now());
    }
}

#[derive(Clone, Debug, Default)]
pub struct Monitor {
    pub filter: Option<Stack>,
    pub fluid: Option<Resource>,
    pub fluid_edit: bool,
    pub fuzzy: bool,
    pub redstone: Redstone,
}

impl Monitor {
    pub fn enabled(&self, world: World<'_>, site: Pos) -> bool {
        self.redstone.active(world.has_neighbor_signal(site))
    }

    pub fn amount(&self, api: Runtime, world: World<'_>, site: Pos) -> Option<u64> {
        if (self.filter.is_none() && self.fluid.is_none()) || !self.enabled(world, site) {
            return None;
        }
        let net = graph(api, world, site).ok()?;
        if let Some(fluid) = &self.fluid {
            fluid_storage::network_amount(api, world, &net, fluid, self.fuzzy)
        } else {
            crate::network_amount(api, world, &net, self.filter.as_ref()?, self.fuzzy)
        }
    }

    pub fn set_filter(&mut self, item: Option<&Stack>) -> bool {
        if let Some(resource) = item
            .filter(|_| self.fluid_edit)
            .and_then(fluid_storage::monitor_container_resource)
        {
            let changed = self.fluid.as_ref() != Some(&resource) || self.filter.is_some();
            self.filter = None;
            self.fluid = Some(resource);
            return changed;
        }
        let next = match item {
            Some(item) => match item.with_count(1).and_then(|raw| Stack::parse(&raw)) {
                Some(item) => Some(item),
                None => return false,
            },
            None => None,
        };
        let fluid_removed = self.fluid.take().is_some();
        if match (&self.filter, &next) {
            (Some(a), Some(b)) => a.same_item(b),
            (None, None) => true,
            _ => false,
        } {
            return fluid_removed;
        }
        self.filter = next;
        true
    }

    pub fn accepts(&self, item: &Stack) -> bool {
        // Fuzzy mode changes the displayed total, not the transfer resource.
        self.filter
            .as_ref()
            .is_some_and(|filter| filter.same_item(item))
    }
}

impl Settings for Monitor {
    fn decode(root: &Compound) -> Option<Self> {
        let Some(saved) = root.get(KEY) else {
            return Some(Self::default());
        };
        let Value::Compound(saved) = saved else {
            return None;
        };
        let filter = match saved.get("filter") {
            None => None,
            Some(Value::Compound(raw)) => {
                let item = Stack::parse(&fastnbt::to_bytes(raw).ok()?)?;
                Some((item.count == 1).then_some(item)?)
            }
            _ => return None,
        };
        let fluid = match saved.get("fluid") {
            None => None,
            Some(raw @ Value::Compound(_)) => {
                if filter.is_some() {
                    return None;
                }
                let mut records = fluid_storage::decode_records(&Value::List(vec![raw.clone()]))?;
                let record = records.pop()?;
                if record.amount != fluid_storage::BUCKET {
                    return None;
                }
                Some(record.resource)
            }
            _ => return None,
        };
        Some(Self {
            filter,
            fluid,
            fluid_edit: match saved.get("fluid_edit") {
                None | Some(Value::Byte(0)) => false,
                Some(Value::Byte(1)) => true,
                _ => return None,
            },
            fuzzy: match saved.get("fuzzy") {
                None | Some(Value::Byte(0)) => false,
                Some(Value::Byte(1)) => true,
                _ => return None,
            },
            redstone: match saved.get("redstone") {
                None => Redstone::Ignore,
                Some(Value::Byte(id)) => Redstone::from_id(*id)?,
                _ => return None,
            },
        })
    }

    fn encode(&self, root: &mut Compound) -> Option<()> {
        let mut saved = Compound::from([
            ("fuzzy".into(), Value::Byte(i8::from(self.fuzzy))),
            ("redstone".into(), Value::Byte(self.redstone.id())),
            ("fluid_edit".into(), Value::Byte(i8::from(self.fluid_edit))),
        ]);
        if let Some(filter) = &self.filter {
            let mut fields = filter.key.clone();
            fields.insert("count".into(), Value::Int(1));
            saved.insert("filter".into(), Value::Compound(fields));
        }
        if let Some(resource) = &self.fluid {
            if self.filter.is_some() {
                return None;
            }
            let Value::List(mut records) =
                fluid_storage::encode_records(&[fluid_storage::Record {
                    resource: resource.clone(),
                    amount: fluid_storage::BUCKET,
                }])
            else {
                return None;
            };
            saved.insert("fluid".into(), records.pop()?);
        }
        root.insert(KEY.into(), Value::Compound(saved));
        Some(())
    }
}

pub fn load(world: World<'_>, site: Pos) -> Option<Monitor> {
    settings::load(world, site)
}

pub fn update(world: World<'_>, site: Pos, change: impl FnOnce(&mut Monitor) -> bool) -> bool {
    settings::update(world, site, change)
}

/// Some means the configured resource is a fluid, so never fall through
/// to an ordinary bucket-item deposit (even if the fluid operation fails).
pub fn insert_fluid(
    api: Runtime,
    ctx: &UseBlock<'_>,
    player: &Player<'_>,
    item: &Stack,
) -> Option<bool> {
    let config = load(ctx.world, ctx.position)?;
    let resource = config.fluid.as_ref()?;
    if !config.enabled(ctx.world, ctx.position)
        || fluid_storage::monitor_container_resource(item).as_ref() != Some(resource)
        || !security_manager::allowed(api, ctx.world, ctx.position, player, Permission::Insert)
    {
        return Some(false);
    }
    let moved = (|| {
        let entity = ctx.player?;
        let slot = player_storage::active_hand_slot(ctx)?;
        let net = graph(api, ctx.world, ctx.position).ok()?;
        let targets = fluid_storage::BucketTargets::network(api, ctx.world, &net, true)?;
        fluid_storage::deposit_monitor_container(
            api,
            ctx.world,
            (entity, slot),
            item,
            resource,
            &targets,
            player.name(),
        )
    })();
    if let Some(amount) = moved {
        remember(ctx, player, item);
        ctx.action_bar(&format!("Stored {amount} mB in fluid storage"));
    } else {
        ctx.action_bar("Fluid storage cannot accept the full container amount");
    }
    Some(moved.is_some())
}

pub fn extract_fluid(
    api: Runtime,
    world: World<'_>,
    site: Pos,
    player: &Player<'_>,
) -> Option<Withdrawal> {
    let config = load(world, site)?;
    let fluid = config.fluid?;
    if !config.redstone.active(world.has_neighbor_signal(site))
        || !security_manager::allowed(api, world, site, player, Permission::Extract)
    {
        return Some(Withdrawal::Unchanged);
    }
    match fluid_storage::monitor_withdraw(api, world, site, player, &fluid) {
        fluid_storage::MonitorPayout::Paid => {
            record_extraction(world, site);
            return Some(Withdrawal::Moved(1));
        }
        fluid_storage::MonitorPayout::Refused => return Some(Withdrawal::Unchanged),
        fluid_storage::MonitorPayout::Unavailable => {}
    }
    // 3.2.1 tries the configured exact output after any failed physical extraction,
    // not just when the network contains zero fluid (a partial bucket can remain).
    let request = may_request(api, world, site, player)
        && graph(api, world, site)
            .is_ok_and(|net| fluid_storage::pattern_fluids(api, world, &net).contains(&fluid));
    Some(if request {
        Withdrawal::Request(CraftResource::Fluid(fluid), fluid_storage::BUCKET)
    } else {
        Withdrawal::Unchanged
    })
}

pub fn insert(api: Runtime, ctx: &UseBlock<'_>, player: &Player<'_>, item: &Stack) -> u32 {
    if !load(ctx.world, ctx.position)
        .is_some_and(|config| config.enabled(ctx.world, ctx.position) && config.accepts(item))
        || !security_manager::allowed(api, ctx.world, ctx.position, player, Permission::Insert)
    {
        return 0;
    }
    let Ok(net) = graph(api, ctx.world, ctx.position) else {
        return 0;
    };
    // The released monitor replaces the hand with the insertion remainder
    // even in creative mode, unlike creative Grid deposits.
    let Some(mut held) = player_storage::HeldDebit::new_consuming(ctx, item) else {
        return 0;
    };
    let moved = network_insert_debit(api, ctx.world, &net, item, player.name(), &mut held).0;
    // The released item strategy returns a remainder even for a full network.
    remember(ctx, player, item);
    moved
}

/// v3.2.1 accepts a second empty-hand use within 500 ms of an insertion.
/// Visit only exact matches of that player's last inserted resource. Each slot
/// is its own transaction; an intervening inventory edit cannot debit another.
pub fn repeat_insert(api: Runtime, ctx: &UseBlock<'_>, player: &Player<'_>) -> Option<u32> {
    let entity = ctx.player?;
    let selected = entity.player_selected_slot().filter(|slot| *slot < 9)?;
    if ctx.sneaking || entity.player_inventory_stack(selected).is_some() {
        return None;
    }
    let key = track_key(ctx.world, ctx.position, player)?;
    let last = INSERTS.lock().ok()?.recent(&key, Instant::now())?;
    let config = load(ctx.world, ctx.position)?;
    let fluid = config.fluid.as_ref().filter(|resource| {
        fluid_storage::monitor_container_resource(&last).as_ref() == Some(*resource)
    });
    if fluid.is_none() && !config.accepts(&last) {
        return None;
    }
    if !config.enabled(ctx.world, ctx.position)
        || !security_manager::allowed(api, ctx.world, ctx.position, player, Permission::Insert)
    {
        return Some(0);
    }
    let Ok(net) = graph(api, ctx.world, ctx.position) else {
        return Some(0);
    };
    let targets = if fluid.is_some() {
        Some(fluid_storage::BucketTargets::network(
            api, ctx.world, &net, true,
        )?)
    } else {
        None
    };
    let mut moved = 0u32;
    let mut fluid_amount = 0u64;
    for slot in 0..41 {
        let Some(item) = entity
            .player_inventory_stack(slot)
            .and_then(|raw| Stack::parse(&raw))
            .filter(|item| item.same_item(&last))
        else {
            continue;
        };
        if let (Some(targets), Some(resource)) = (&targets, fluid) {
            if let Some(amount) = fluid_storage::deposit_monitor_container(
                api,
                ctx.world,
                (entity, slot),
                &item,
                resource,
                targets,
                player.name(),
            ) {
                moved += 1;
                fluid_amount += u64::from(amount);
            }
        } else if let Some(mut debit) =
            player_storage::HeldDebit::from_inventory_slot(entity, ctx.world, slot, &item)
        {
            moved += network_insert_debit(api, ctx.world, &net, &item, player.name(), &mut debit).0;
        }
    }
    if moved > 0 {
        if fluid.is_some() {
            ctx.action_bar(&format!("Stored {fluid_amount} mB in fluid storage"));
        } else {
            ctx.action_bar(&format!("Inserted {moved} items"));
        }
    }
    Some(moved)
}

pub enum Withdrawal {
    Unchanged,
    Moved(u32),
    Request(CraftResource, u64),
}

struct FluidAttack {
    key: MonitorKey,
    state: u32,
    actor: i32,
    name: String,
    origin: [f64; 3],
    fluid: Resource,
    tick: u64,
}

const MAX_FLUID_ATTACKS: usize = 64;
const ATTACK_TTL: u64 = 4;
static PENDING_FLUID_ATTACKS: Mutex<Vec<FluidAttack>> = Mutex::new(Vec::new());
static HAS_FLUID_ATTACKS: AtomicBool = AtomicBool::new(false);

fn queue_fluid_attack(request: FluidAttack) {
    let Ok(mut pending) = PENDING_FLUID_ATTACKS.try_lock() else {
        return;
    };
    if pending.len() < MAX_FLUID_ATTACKS {
        pending.push(request);
        HAS_FLUID_ATTACKS.store(true, Ordering::Release);
    }
}

/// Registered inventories lend a prospective debit only inside the owning
/// module's serial content tick, never inside the native attack packet callback.
pub(crate) fn tick_attacks(api: Runtime, world: World<'_>, now: u64) {
    if !HAS_FLUID_ATTACKS.load(Ordering::Acquire) {
        return;
    }
    let (Some(dimension), Ok(_guard)) = (world.dimension_id(), crate::OPERATIONS.try_lock()) else {
        return;
    };
    let requests = {
        let Ok(mut pending) = PENDING_FLUID_ATTACKS.try_lock() else {
            return;
        };
        pending.retain(|request| now.saturating_sub(request.tick) <= ATTACK_TTL);
        let requests: Vec<_> = pending
            .extract_if(.., |request| request.key.dimension == dimension)
            .collect();
        HAS_FLUID_ATTACKS.store(!pending.is_empty(), Ordering::Release);
        requests
    };
    for request in requests {
        let site = request.key.site;
        let _ = api.entities.with_entity(world, request.actor, |actor| {
            let player = actor.as_player()?;
            let pos = player.position();
            let moved = (pos.x - request.origin[0]).powi(2)
                + (pos.y - request.origin[1]).powi(2)
                + (pos.z - request.origin[2]).powi(2);
            if player.name() != request.name
                || !matches!(api.mobs.game_mode(actor), Some(0 | 2))
                || !crate::within_reach(&player, dimension, site)
                || !moved.is_finite()
                || moved > 1.0
                || !world.entity_snapshot(site).is_some_and(|before| {
                    before.incarnation == request.key.incarnation && before.state == request.state
                })
                || load(world, site).and_then(|config| config.fluid).as_ref()
                    != Some(&request.fluid)
            {
                return None;
            }
            finish_attack(
                api,
                world,
                site,
                &player,
                extract_fluid(api, world, site, &player)?,
            );
            Some(())
        });
    }
}

/// StorageMonitorBlock.attack in v3.2.1 runs only on the displayed face.
/// Observe the start of mining; the release does not cancel the native break.
pub fn attacked(ctx: &BlockAttackStart<'_>) -> bool {
    let Some(api) = crate::RUNTIME.get().copied() else {
        return false;
    };
    if !crate::blocks::kind(api.content, ctx.state).is_some_and(|(definition, face)| {
        definition.role == crate::network::Role::StorageMonitor && face == ctx.face
    }) || !matches!(api.mobs.game_mode(ctx.player), Some(0 | 2))
    {
        return false;
    }
    let Some(player) = ctx.player.as_player() else {
        return false;
    };
    let Some(current) = ctx
        .world
        .entity_snapshot(ctx.position)
        .filter(|before| before.state == ctx.state)
    else {
        return false;
    };
    if let Some(fluid) = load(ctx.world, ctx.position).and_then(|config| config.fluid) {
        if let Some(dimension) = ctx.world.dimension_id() {
            let pos = player.position();
            queue_fluid_attack(FluidAttack {
                key: MonitorKey {
                    dimension,
                    site: ctx.position,
                    incarnation: current.incarnation,
                },
                state: ctx.state,
                actor: ctx.player.id(),
                name: player.name().into(),
                origin: [pos.x, pos.y, pos.z],
                fluid,
                tick: moddedmc_api::tick_count(),
            });
        }
        return false;
    }
    let Ok(_guard) = crate::OPERATIONS.lock() else {
        return false;
    };
    // The packet's observed state is not authority after waiting for the lock.
    if !ctx
        .world
        .entity_snapshot(ctx.position)
        .is_some_and(|snapshot| {
            snapshot.state == ctx.state && snapshot.incarnation == current.incarnation
        })
        || load(ctx.world, ctx.position).is_some_and(|config| config.fluid.is_some())
    {
        return false;
    }
    let withdrawal = extract(api, ctx.world, ctx.position, &player, !ctx.sneaking);
    finish_attack(api, ctx.world, ctx.position, &player, withdrawal);
    false
}

fn finish_attack(
    api: Runtime,
    world: World<'_>,
    site: Pos,
    player: &Player<'_>,
    withdrawal: Withdrawal,
) {
    let moved = match withdrawal {
        Withdrawal::Unchanged => false,
        Withdrawal::Moved(_) => true,
        Withdrawal::Request(resource, amount) => {
            let _ = crate::show_view(
                player,
                world,
                site,
                0,
                crate::Opened::AtBlock,
                crate::ViewMode::Request(resource, amount),
            );
            false
        }
    };
    if moved {
        // The original pickup cue has volume .2 and triangular random pitch.
        let bits = RandomState::new().hash_one(site);
        let a = (bits & 0x00ff_ffff) as f32 / 16_777_216.0;
        let b = ((bits >> 24) & 0x00ff_ffff) as f32 / 16_777_216.0;
        api.effects.play_sound(
            world,
            [
                f64::from(site.x) + 0.5,
                f64::from(site.y) + 0.5,
                f64::from(site.z) + 0.5,
            ],
            "minecraft:entity.item.pickup",
            SOUND_PLAYERS,
            0.2,
            ((a - b) * 0.7 + 1.0) * 2.0,
        );
    }
}

/// Revalidate a monitor's active exact filter when opening or using its
/// autocrafting request. Redstone can change without changing saved NBT.
pub fn request_enabled(world: World<'_>, site: Pos, resource: &CraftResource) -> bool {
    load(world, site).is_some_and(|config| {
        config.enabled(world, site)
            && match resource {
                CraftResource::Item(item) => config.accepts(item),
                CraftResource::Fluid(fluid) => config.fluid.as_ref() == Some(fluid),
            }
    })
}

pub fn extract(
    api: Runtime,
    world: World<'_>,
    site: Pos,
    player: &Player<'_>,
    full: bool,
) -> Withdrawal {
    if !security_manager::allowed(api, world, site, player, Permission::Extract) {
        return Withdrawal::Unchanged;
    }
    let Some(filter) = load(world, site)
        .filter(|config| config.enabled(world, site))
        .and_then(|config| config.filter)
    else {
        return Withdrawal::Unchanged;
    };
    let Ok(net) = graph(api, world, site) else {
        return Withdrawal::Unchanged;
    };
    let Some(limit) = filter
        .with_count(1)
        .and_then(|raw| api.stacks.info(&raw))
        .map(|info| info.max_count)
    else {
        return Withdrawal::Unchanged;
    };
    let wanted = if full { limit } else { 1 };
    let Some(moved) = player_storage::withdraw(api, world, &net, player, &filter, wanted) else {
        return Withdrawal::Unchanged;
    };
    if moved > 0 {
        record_extraction(world, site);
        return Withdrawal::Moved(moved);
    }
    // The release requests a craft after an unsuccessful physical extraction.
    // Preserve the empty path and also admit a completely observed ordinary
    // local catalogue whose matching visible stock is explicitly insert-only.
    let can_request = match crate::network_amount(api, world, &net, &filter, false) {
        Some(0) => true,
        Some(visible) => only_insert_only_visible(api, world, &net, &filter, visible),
        None => false,
    };
    if !can_request || !may_request(api, world, site, player) {
        return Withdrawal::Unchanged;
    }
    if crate::craftable(api, world, &net)
        .iter()
        .any(|resource| resource.same_item(&filter))
    {
        Withdrawal::Request(CraftResource::Item(filter), 1)
    } else {
        Withdrawal::Unchanged
    }
}

fn only_insert_only_visible(
    api: Runtime,
    world: World<'_>,
    net: &Network,
    filter: &Stack,
    visible: u64,
) -> bool {
    if net.nodes.values().any(|node| {
        matches!(
            node.role,
            Role::External
                | Role::Interface
                | Role::DiskInterface
                | Role::NetworkTransmitter
                | Role::NetworkReceiver
                | Role::Relay
        )
    }) || !net.external.is_empty()
        || !net.bridges.is_empty()
    {
        return false;
    }
    let Some(targets) = storage_policy::targets(api, world, net, false) else {
        return false;
    };
    insert_only_amount(
        filter,
        targets.into_iter().map(|target| {
            if target.is_interface() || target.policy.redstone != Redstone::Ignore {
                return None;
            }
            Some((target.policy.access, target.records(world)?))
        }),
    ) == Some(visible)
        && visible != 0
}

fn insert_only_amount(
    filter: &Stack,
    targets: impl IntoIterator<Item = Option<(Access, Vec<disk::Record>)>>,
) -> Option<u64> {
    let mut total = 0u64;
    for target in targets {
        let (access, records) = target?;
        for record in records {
            if record.count == 0 || !record.sample.same_item(filter) {
                continue;
            }
            if access != Access::Insert {
                return None;
            }
            total = total.checked_add(record.count)?;
        }
    }
    Some(total)
}

fn may_request(api: Runtime, world: World<'_>, site: Pos, player: &Player<'_>) -> bool {
    security_manager::allowed(api, world, site, player, Permission::Autocrafting)
        && MonitorKey::at(world, site).is_some_and(|key| {
            EXTRACTS
                .lock()
                .is_ok_and(|mut tracker| !tracker.recent(key, Instant::now()))
        })
}

#[cfg(test)]
mod extract_delay_tests {
    use super::{
        Access, CRAFT_DELAY, Duration, ExtractTracker, Instant, MonitorKey, Pos, Stack, disk,
        insert_only_amount,
    };
    use fastnbt::Value;

    fn record(sample: &Stack, count: u64) -> disk::Record {
        disk::Record {
            sample: sample.clone(),
            count,
        }
    }

    #[test]
    fn only_complete_insert_only_exact_matches_are_eligible() -> Result<(), &'static str> {
        let plain = Stack::of("minecraft:oak_planks").ok_or("plain")?;
        let log = Stack::of("minecraft:oak_log").ok_or("log")?;
        let mut fields = plain.fields_with_count(1).ok_or("fields")?;
        fields.insert(
            "components".into(),
            Value::Compound(std::collections::HashMap::from([(
                "minecraft:custom_data".into(),
                Value::Compound(std::collections::HashMap::from([(
                    "Mark".into(),
                    Value::Int(4),
                )])),
            )])),
        );
        let bytes = fastnbt::to_bytes(&fields).map_err(|_| "marked bytes")?;
        let marked = Stack::parse(&bytes).ok_or("marked")?;
        assert!(!plain.same_item(&marked));
        assert_eq!(
            insert_only_amount(
                &plain,
                [
                    Some((Access::Insert, vec![record(&plain, 7)])),
                    Some((Access::Both, vec![record(&log, 2), record(&marked, 3)])),
                ],
            ),
            Some(7)
        );
        for access in [Access::Both, Access::Extract] {
            assert_eq!(
                insert_only_amount(
                    &plain,
                    [
                        Some((Access::Insert, vec![record(&plain, 7)])),
                        Some((access, vec![record(&plain, 1)])),
                    ],
                ),
                None
            );
        }
        assert_eq!(
            insert_only_amount(
                &plain,
                [Some((Access::Insert, vec![record(&plain, 7)])), None],
            ),
            None
        );
        assert_eq!(
            insert_only_amount(
                &plain,
                [Some((
                    Access::Insert,
                    vec![record(&plain, u64::MAX), record(&plain, 1)],
                ))],
            ),
            None
        );
        assert_eq!(insert_only_amount(&plain, []), Some(0));
        Ok(())
    }

    #[test]
    fn one_physical_monitor_suppresses_failed_attacks_through_250_ms_only() {
        let key = MonitorKey {
            dimension: "minecraft:overworld",
            site: Pos { x: 1, y: 64, z: 4 },
            incarnation: 7,
        };
        let other = MonitorKey {
            incarnation: 8,
            ..key
        };
        let mut tracker = ExtractTracker::default();
        let t = Instant::now();
        tracker.record(key, t);
        assert!(!tracker.recent(other, t));
        assert!(tracker.recent(key, t + CRAFT_DELAY));
        assert!(!tracker.recent(key, t + CRAFT_DELAY + Duration::from_millis(1)));
    }
}
