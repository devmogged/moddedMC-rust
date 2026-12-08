//! Released Storage Monitor settings, front-face attack and exact transfers.
use crate::{
    Runtime,
    fluid_storage::{self, Resource},
    graph, network_insert_debit, player_storage,
    security_manager::{self, Permission},
    settings::{self, Compound, Settings},
    stack::Stack,
    storage_policy::{self, Redstone},
};
use fastnbt::Value;
use moddedmc_api::{
    Player, Pos,
    content::World,
    effects::SOUND_PLAYERS,
    interaction::{BlockAttackStart, UseBlock},
    player_transactions::BlockEntityEdit,
};
use std::{
    collections::HashMap,
    hash::{BuildHasher, RandomState},
    sync::{LazyLock, Mutex},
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

    pub fn set_filter(&mut self, item: Option<&Stack>) -> bool {
        if let Some(resource) = item
            .filter(|_| self.fluid_edit)
            .and_then(fluid_storage::from_bucket)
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
        || fluid_storage::from_bucket(item).as_ref() != Some(resource)
        || !security_manager::allowed(api, ctx.world, ctx.position, player, Permission::Insert)
    {
        return Some(false);
    }
    let moved = (|| {
        let entity = ctx.player?;
        let slot = entity.player_selected_slot().filter(|slot| *slot < 9)?;
        let net = graph(api, ctx.world, ctx.position).ok()?;
        let targets = fluid_storage::BucketTargets::network(api, ctx.world, &net, true)?;
        Some(fluid_storage::deposit_bucket(
            api,
            ctx.world,
            entity,
            slot,
            item,
            &targets,
            player.name(),
        ))
    })()
    .unwrap_or(false);
    if moved {
        remember(ctx, player, item);
        ctx.action_bar("Stored 1000 mB in fluid storage");
    } else {
        ctx.action_bar("Fluid storage cannot accept a whole bucket");
    }
    Some(moved)
}

pub fn extract_fluid(
    api: Runtime,
    world: World<'_>,
    site: Pos,
    player: &Player<'_>,
) -> Option<bool> {
    let config = load(world, site)?;
    let resource = config.fluid.as_ref()?;
    let moved = config.enabled(world, site)
        && fluid_storage::withdraw_bucket(api, world, site, player, resource);
    if moved {
        record_extraction(world, site);
    }
    Some(moved)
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
    let fluid = config
        .fluid
        .as_ref()
        .is_some_and(|resource| fluid_storage::from_bucket(&last).as_ref() == Some(resource));
    if !fluid && !config.accepts(&last) {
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
    let targets = if fluid {
        Some(fluid_storage::BucketTargets::network(
            api, ctx.world, &net, true,
        )?)
    } else {
        None
    };
    let mut moved = 0u32;
    for slot in 0..41 {
        let Some(item) = entity
            .player_inventory_stack(slot)
            .and_then(|raw| Stack::parse(&raw))
            .filter(|item| item.same_item(&last))
        else {
            continue;
        };
        if let Some(targets) = &targets {
            if fluid_storage::deposit_bucket(
                api,
                ctx.world,
                entity,
                slot,
                &item,
                targets,
                player.name(),
            ) {
                moved += 1;
            }
        } else if let Some(mut debit) =
            player_storage::HeldDebit::from_inventory_slot(entity, ctx.world, slot, &item)
        {
            moved += network_insert_debit(api, ctx.world, &net, &item, player.name(), &mut debit).0;
        }
    }
    if moved > 0 {
        if fluid {
            ctx.action_bar(&format!(
                "Stored {} mB in fluid storage",
                u64::from(moved) * fluid_storage::BUCKET
            ));
        } else {
            ctx.action_bar(&format!("Inserted {moved} items"));
        }
    }
    Some(moved)
}

pub enum Withdrawal {
    Unchanged,
    Moved(u32),
    Request(Stack),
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
    let Ok(_guard) = crate::OPERATIONS.lock() else {
        return false;
    };
    // The packet's observed state is not authority after waiting for the lock.
    if !ctx
        .world
        .entity_snapshot(ctx.position)
        .is_some_and(|snapshot| snapshot.state == ctx.state)
    {
        return false;
    }
    let moved = if let Some(moved) = extract_fluid(api, ctx.world, ctx.position, &player) {
        moved
    } else {
        match extract(api, ctx.world, ctx.position, &player, !ctx.sneaking) {
            Withdrawal::Unchanged => false,
            Withdrawal::Moved(_) => true,
            Withdrawal::Request(resource) => {
                let _ = crate::show_view(
                    &player,
                    ctx.world,
                    ctx.position,
                    0,
                    crate::Opened::AtBlock,
                    Some((resource, 1)),
                    false,
                );
                false
            }
        }
    };
    if moved {
        // The original pickup cue has volume .2 and triangular random pitch.
        let bits = RandomState::new().hash_one(ctx.position);
        let a = (bits & 0x00ff_ffff) as f32 / 16_777_216.0;
        let b = ((bits >> 24) & 0x00ff_ffff) as f32 / 16_777_216.0;
        api.effects.play_sound(
            ctx.world,
            [
                f64::from(ctx.position.x) + 0.5,
                f64::from(ctx.position.y) + 0.5,
                f64::from(ctx.position.z) + 0.5,
            ],
            "minecraft:entity.item.pickup",
            SOUND_PLAYERS,
            0.2,
            ((a - b) * 0.7 + 1.0) * 2.0,
        );
    }
    false
}

/// Revalidate a monitor's active exact filter when opening or using its
/// autocrafting request. Redstone can change without changing saved NBT.
pub fn request_enabled(world: World<'_>, site: Pos, resource: &Stack) -> bool {
    load(world, site).is_some_and(|config| config.enabled(world, site) && config.accepts(resource))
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
    let Some(targets) = storage_policy::targets(api, world, &net, false) else {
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
    let mut remaining = wanted;
    let mut available = false;
    for target in targets {
        if remaining == 0 {
            break;
        }
        let Some((snapshot, replacement, moved)) =
            target.prepare_move_as(world, &filter, remaining, false, Some(player.name()))
        else {
            continue;
        };
        available = true;
        let Some(item) = filter.with_count(moved.accepted) else {
            break;
        };
        // The storage target owns the extracted items; debit its exact image
        // together with inventory insertion and any overflow at the player.
        if !player
            .with_entity_context(|_, entity| {
                api.block_overflow_give.give_block(
                    world,
                    entity,
                    &item,
                    BlockEntityEdit {
                        position: target.site,
                        expected: &snapshot,
                        replacement: &replacement,
                    },
                )
            })
            .unwrap_or(false)
        {
            break;
        }
        remaining -= moved.accepted;
    }
    let moved = wanted - remaining;
    if moved > 0 {
        record_extraction(world, site);
        return Withdrawal::Moved(moved);
    }
    // If a source was available, a failed player/storage transaction is not
    // a missing resource. In particular, do not offer a craft on a rejected debit.
    // The current monitor cannot extract from external providers. Do not
    // substitute crafting for a resource that is visible there, or for an
    // unavailable network snapshot.
    if available
        || crate::network_amount(api, world, &net, &filter, false) != Some(0)
        || !security_manager::allowed(api, world, site, player, Permission::Autocrafting)
    {
        return Withdrawal::Unchanged;
    }
    let Some(key) = MonitorKey::at(world, site) else {
        return Withdrawal::Unchanged;
    };
    let Ok(mut tracker) = EXTRACTS.lock() else {
        return Withdrawal::Unchanged;
    };
    if tracker.recent(key, Instant::now()) {
        return Withdrawal::Unchanged;
    }
    drop(tracker);
    if crate::craftable(api, world, &net)
        .iter()
        .any(|resource| resource.same_item(&filter))
    {
        Withdrawal::Request(filter)
    } else {
        Withdrawal::Unchanged
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn extraction_cooldown_is_per_monitor_and_expires_after_250_ms() {
        let mut tracker = ExtractTracker::default();
        let key = MonitorKey {
            dimension: "minecraft:overworld",
            site: Pos { x: 1, y: 2, z: 3 },
            incarnation: 4,
        };
        let now = Instant::now();
        assert!(!tracker.recent(key, now));
        tracker.record(key, now);
        assert!(tracker.recent(key, now + CRAFT_DELAY));
        assert!(!tracker.recent(
            MonitorKey {
                incarnation: 5,
                ..key
            },
            now
        ));
        assert!(!tracker.recent(
            MonitorKey {
                dimension: "minecraft:the_nether",
                ..key
            },
            now
        ));
        assert!(!tracker.recent(key, now + CRAFT_DELAY + Duration::from_millis(1)));
    }

    #[test]
    fn settings_roundtrip_and_fuzzy_never_changes_transfer_identity() {
        let mut state = Monitor::default();
        let item = Stack::of("minecraft:iron_ingot").unwrap();
        assert!(state.set_filter(Some(&item)));
        state.fuzzy = true;
        state.redstone = Redstone::High;
        let mut root = Compound::new();
        state.encode(&mut root).unwrap();
        let mut saved = Monitor::decode(&root).unwrap();
        assert!(saved.fuzzy && saved.redstone == Redstone::High);
        assert!(saved.accepts(&item));
        assert!(!saved.accepts(&Stack::of("minecraft:gold_ingot").unwrap()));
        assert!(saved.set_filter(None));
        assert!(!saved.accepts(&item));
    }

    #[test]
    fn fluid_selector_keeps_bucket_item_and_fluid_identity_distinct() {
        let mut state = Monitor::default();
        let water = Stack::of("minecraft:water_bucket").unwrap();
        assert!(state.set_filter(Some(&water)));
        assert!(state.accepts(&water));
        state.fluid_edit = true;
        assert!(state.set_filter(Some(&water)));
        assert!(!state.accepts(&water));
        assert_eq!(state.fluid, Some(Resource::vanilla("minecraft:water")));
        let mut root = Compound::new();
        state.encode(&mut root).unwrap();
        let mut saved = Monitor::decode(&root).unwrap();
        assert_eq!(saved.fluid, state.fluid);
        assert!(saved.fluid_edit);
        assert!(saved.set_filter(None));
        assert!(saved.fluid.is_none());
    }

    #[test]
    fn repeat_window_is_player_monitor_and_incarnation_specific() {
        let mut tracker = InsertTracker::default();
        let key = TrackKey {
            dimension: "minecraft:overworld",
            site: Pos { x: 1, y: 2, z: 3 },
            incarnation: 4,
            player: "alice".into(),
        };
        let now = Instant::now();
        let item = Stack::of("minecraft:iron_ingot").unwrap();
        tracker.record(key.clone(), &item, now);
        assert!(
            tracker
                .recent(&key, now + REPEAT_DELAY)
                .unwrap()
                .same_item(&item)
        );
        assert!(
            tracker
                .recent(
                    &TrackKey {
                        player: "bob".into(),
                        ..key.clone()
                    },
                    now
                )
                .is_none()
        );
        assert!(
            tracker
                .recent(
                    &TrackKey {
                        incarnation: 5,
                        ..key.clone()
                    },
                    now
                )
                .is_none()
        );
        assert!(
            tracker
                .recent(
                    &TrackKey {
                        dimension: "minecraft:the_nether",
                        ..key.clone()
                    },
                    now
                )
                .is_none()
        );
        assert!(
            tracker
                .recent(&key, now + REPEAT_DELAY + Duration::from_millis(1))
                .is_none()
        );
    }
}
