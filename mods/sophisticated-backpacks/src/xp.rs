//! Experience pump: the tank is the sole stored XP balance.
use super::*;

pub(super) const ID: &str = "sophisticatedbackpacks:xp_pump_upgrade";
pub(super) const FLUID: &str = "sophisticatedcore:xp_still";
const RATIO: u32 = 20;
const KEY: &str = "sophisticatedbackpacks:xp_pump";
pub(super) const FIRST_PAGE: u8 = 64;
pub(super) const DIRECTION: u64 = 330;
pub(super) const LEVEL_DOWN: u64 = 331;
pub(super) const LEVEL_UP: u64 = 332;
pub(super) const STORE_ALL: u64 = 333;
pub(super) const TAKE_ALL: u64 = 334;
pub(super) const STORE_LEVEL: u64 = 335;
pub(super) const TAKE_LEVEL: u64 = 336;
const STORE_COUNT: u64 = 337;
const TAKE_COUNT: u64 = 338;
const STORE_COUNT_DOWN: u64 = 339;
const TAKE_COUNT_DOWN: u64 = 340;
const MEND: u64 = 341;

#[derive(Clone, Copy, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Config {
    mending_on: bool,
    max_xp_points_per_mending: u32,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            mending_on: true,
            max_xp_points_per_mending: 5,
        }
    }
}

static CONFIG: OnceLock<Config> = OnceLock::new();

pub(super) fn configure() {
    CONFIG.get_or_init(
        || match std::fs::read(moddedmc_api::data_dir().join("xp_pump.json")) {
            Ok(bytes) => serde_json::from_slice::<Config>(&bytes)
                .ok()
                .filter(|c| (1..=20).contains(&c.max_xp_points_per_mending))
                .unwrap_or_else(|| {
                    moddedmc_api::warn("Backpacks: invalid xp_pump.json; using release defaults");
                    Config::default()
                }),
            Err(_) => Config::default(),
        },
    );
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub(super) enum Direction {
    Input,
    Output,
    Keep,
    Off,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(default)]
pub(super) struct Pump {
    pub direction: Direction,
    pub level: u32,
    pub store_levels: u32,
    pub take_levels: u32,
    pub mend_items: bool,
}

impl Default for Pump {
    fn default() -> Self {
        Self {
            direction: Direction::Input,
            level: 10,
            store_levels: 1,
            take_levels: 1,
            mend_items: true,
        }
    }
}

pub(super) fn index(page: u8) -> Option<usize> {
    page.checked_sub(FIRST_PAGE)
        .filter(|&n| n < MAX_UPGRADES)
        .map(usize::from)
}

impl Pump {
    pub fn decode(raw: &[u8]) -> Option<Self> {
        if single_item_id(raw).as_deref() != Some(ID) {
            return None;
        }
        match tank::field(raw, KEY)? {
            None => Some(Self::default()),
            Some(Value::ByteArray(bytes)) => {
                let bytes: Vec<_> = bytes.iter().map(|&v| v as u8).collect();
                let settings: Self = serde_json::from_slice(&bytes).ok()?;
                (settings.level <= 10_000
                    && (1..=10_000).contains(&settings.store_levels)
                    && (1..=10_000).contains(&settings.take_levels))
                .then_some(settings)
            }
            _ => None,
        }
    }

    pub fn encode(self, raw: &[u8]) -> Stack {
        let bytes = serde_json::to_vec(&self).ok()?;
        tank::set_field(
            raw,
            KEY,
            Value::ByteArray(fastnbt::ByteArray::new(
                bytes.into_iter().map(|v| v as i8).collect(),
            )),
        )
    }

    pub fn edit(&mut self, tag: u64) -> bool {
        match tag {
            DIRECTION => {
                self.direction = match self.direction {
                    Direction::Input => Direction::Output,
                    Direction::Output => Direction::Keep,
                    Direction::Keep => Direction::Off,
                    Direction::Off => Direction::Input,
                }
            }
            LEVEL_DOWN => self.level = self.level.saturating_sub(1),
            LEVEL_UP => self.level = (self.level + 1).min(10_000),
            STORE_COUNT => self.store_levels = (self.store_levels + 1).min(10_000),
            TAKE_COUNT => self.take_levels = (self.take_levels + 1).min(10_000),
            STORE_COUNT_DOWN => self.store_levels = self.store_levels.saturating_sub(1).max(1),
            TAKE_COUNT_DOWN => self.take_levels = self.take_levels.saturating_sub(1).max(1),
            MEND => self.mend_items = !self.mend_items,
            _ => return false,
        }
        true
    }

    fn requested(self, balance: i32, tag: Option<u64>) -> i32 {
        match tag {
            Some(STORE_ALL) => -balance,
            Some(TAKE_ALL) => (points(10_000) - balance).max(0),
            Some(STORE_LEVEL) => {
                points(level_for(balance).saturating_sub(self.store_levels)) - balance
            }
            Some(TAKE_LEVEL) => {
                points(level_for(balance).saturating_add(self.take_levels)) - balance
            }
            Some(_) => 0,
            None => {
                let difference = points(self.level) - balance;
                match self.direction {
                    Direction::Input => difference.min(0),
                    Direction::Output => difference.max(0),
                    Direction::Keep => difference,
                    Direction::Off => 0,
                }
            }
        }
    }
}

fn exact_points(level: u32) -> i64 {
    let l = i64::from(level.min(100_000));
    match l {
        0..=15 => l * l + 6 * l,
        16..=30 => (5 * l * l - 81 * l + 720) / 2,
        _ => (9 * l * l - 325 * l + 4440) / 2,
    }
}

fn points(level: u32) -> i32 {
    exact_points(level).min(i64::from(i32::MAX)) as i32
}

fn level_for(balance: i32) -> u32 {
    // Bounded binary search; large balances never scan tens of thousands of levels.
    let (mut low, mut high) = (0u32, 100_000u32);
    while low < high {
        let mid = (low + high).div_ceil(2);
        if exact_points(mid) <= i64::from(balance) {
            low = mid;
        } else {
            high = mid - 1;
        }
    }
    low
}

/// Move whole points only, including when a tank is almost full or empty.
fn plan(bag: &mut Bag, requested: i32, automatic: bool) -> i32 {
    if requested == 0 {
        return 0;
    }
    let cap = tank::capacity(bag, &bag.upgrades);
    // Released tank transfer rate: 20 mB per row and stack multiplier,
    // with at least one bucket per operation. Manual XP buttons bypass it.
    let limit = if automatic {
        tank::max_in_out(bag)
    } else {
        u32::MAX
    };
    let mut remaining = requested.unsigned_abs();
    for raw in bag.upgrades.iter_mut().flatten() {
        let Some(mut state) = tank::Tank::decode(raw) else {
            continue;
        };
        if !state.components.is_empty() {
            continue;
        }
        let available = if requested < 0 {
            if state.fluid.as_deref().is_some_and(|id| id != FLUID) {
                continue;
            }
            cap.saturating_sub(state.amount)
        } else {
            if state.fluid.as_deref() != Some(FLUID) {
                continue;
            }
            state.amount
        };
        let count = remaining.min(available.min(limit) / RATIO);
        if count == 0 {
            continue;
        }
        let amount = count * RATIO;
        let moved = if requested < 0 {
            state.insert(FLUID, amount, cap)
        } else {
            state.extract(FLUID, amount)
        };
        if moved != amount {
            continue;
        }
        if let Some(next) = state.encode(raw) {
            *raw = next;
            remaining -= count;
        }
        if remaining == 0 {
            break;
        }
    }
    let moved = (requested.unsigned_abs() - remaining) as i32;
    if requested < 0 { -moved } else { moved }
}

/// Magnets insert into the same XP fluid handler without the XP pump's rate cap.
pub(super) fn fill_from_orb(bag: &mut Bag, points: u32) -> u32 {
    plan(bag, -(points.min(i32::MAX as u32) as i32), false).unsigned_abs()
}

pub(super) fn can_fill_orb(bag: &Bag) -> bool {
    let cap = tank::capacity(bag, &bag.upgrades);
    bag.upgrades
        .iter()
        .flatten()
        .filter_map(|raw| tank::Tank::decode(raw))
        .any(|state| {
            state.components.is_empty()
                && state.fluid.as_deref().is_none_or(|id| id == FLUID)
                && cap.saturating_sub(state.amount) >= RATIO
        })
}

fn plan_next_exchange(
    store: &mut Store,
    members: &[u64],
    id: u64,
    only: Option<usize>,
    balance: i32,
    tag: Option<u64>,
    start: usize,
) -> Option<(i32, usize)> {
    let mut ordinal = 0;
    for upgrade in inception::upgrade_bags(members) {
        if only.is_some() && upgrade != id {
            continue;
        }
        let slots = store.bags.get(&upgrade)?.upgrades.len();
        for slot in 0..slots {
            ordinal += 1;
            if ordinal <= start || only.is_some_and(|wanted| wanted != slot) {
                continue;
            }
            let Some(pump) = store.bags.get(&upgrade)?.upgrades[slot]
                .as_deref()
                .and_then(Pump::decode)
            else {
                continue;
            };
            let requested = pump.requested(balance, tag);
            if requested == 0 {
                continue;
            }
            let mut delta = 0;
            for source in inception::ordered(store, upgrade, members, inception::upgrades_enabled())
            {
                delta += plan(
                    store.bags.get_mut(&source)?,
                    requested - delta,
                    tag.is_none(),
                );
                if delta == requested {
                    break;
                }
            }
            if delta != 0 {
                return Some((delta, ordinal));
            }
        }
    }
    None
}

pub(super) fn controls(pump: Pump) -> Vec<(u8, u64, &'static str, String)> {
    let mut controls = vec![
        (
            10,
            DIRECTION,
            "minecraft:comparator",
            format!("Automatic direction: {:?}", pump.direction),
        ),
        (
            12,
            LEVEL_DOWN,
            "minecraft:arrow",
            "Lower target level".into(),
        ),
        (
            14,
            LEVEL_UP,
            "minecraft:arrow",
            format!("Raise target level (currently {})", pump.level),
        ),
        (
            28,
            STORE_LEVEL,
            "minecraft:experience_bottle",
            format!("Store {} level(s)", pump.store_levels),
        ),
        (29, STORE_ALL, "minecraft:hopper", "Store all XP".into()),
        (
            33,
            TAKE_LEVEL,
            "minecraft:experience_bottle",
            format!("Take {} level(s)", pump.take_levels),
        ),
        (34, TAKE_ALL, "minecraft:chest", "Take all XP".into()),
        (
            37,
            STORE_COUNT,
            "minecraft:comparator",
            format!("Increase levels to store (currently {})", pump.store_levels),
        ),
        (
            43,
            TAKE_COUNT,
            "minecraft:comparator",
            format!("Increase levels to take (currently {})", pump.take_levels),
        ),
        (
            36,
            STORE_COUNT_DOWN,
            "minecraft:arrow",
            "Decrease levels to store".into(),
        ),
        (
            42,
            TAKE_COUNT_DOWN,
            "minecraft:arrow",
            "Decrease levels to take".into(),
        ),
    ];
    if CONFIG.get().copied().unwrap_or_default().mending_on {
        controls.push((
            16,
            MEND,
            "minecraft:anvil",
            format!(
                "Mend equipped items: {}",
                if pump.mend_items { "On" } else { "Off" }
            ),
        ));
    }
    controls
}

fn in_range(position: moddedmc_api::Position, block: [i32; 3]) -> bool {
    [position.x, position.y, position.z]
        .into_iter()
        .zip(block)
        .all(|(p, b)| p >= f64::from(b) - 3.0 && p < f64::from(b) + 4.0)
}

fn accessible(
    world: World<'_>,
    entity: Entity<'_>,
    store: &Store,
    id: u64,
    tier: u8,
    placed: Option<&PlacedCarrier>,
) -> bool {
    match placed {
        None => store.root_lockout(id, tier).is_none() && has_bag(entity, id, tier),
        Some(placement) => {
            store.placed.get(&id) == Some(placement)
                && world.dimension_id() == Some(placement.dimension.as_str())
                && entity
                    .as_player()
                    .is_some_and(|p| in_range(p.position(), placement.position))
                && pump::live_endpoint(world, store, id, placement)
                && no_foreign_carrier(world, None, id)
        }
    }
}

pub(super) fn exchange(
    world: World<'_>,
    entity: Entity<'_>,
    ctx: Context,
    slot: usize,
    tag: u64,
) -> bool {
    let Some(store) = read(world) else {
        return false;
    };
    let (Some(host), Some(&kind), Some(player)) = (HOST.get(), KIND.get(), entity.as_player())
    else {
        return false;
    };
    if index(ctx.page) != Some(slot)
        || !active(ctx)
        || !store.live_context(world, ctx)
        || !authorized_context(world, entity, ctx)
        || host.cursor.get(&player, kind, ctx.menu).is_none()
    {
        return false;
    }
    let placement = ctx.placed.and_then(|_| store.placed.get(&ctx.bag));
    exchange_at(
        world,
        entity,
        (ctx.bag, ctx.carrier_tier()),
        (Some(slot), Some(tag)),
        placement,
        None,
        Some(ctx),
    )
    .is_some()
}

fn exchange_at(
    world: World<'_>,
    entity: Entity<'_>,
    carrier: (u64, u8),
    manual: (Option<usize>, Option<u64>),
    placed: Option<&PlacedCarrier>,
    target: Option<(u64, usize)>,
    manual_context: Option<Context>,
) -> Option<usize> {
    let (id, tier) = carrier;
    let (only, tag) = manual;
    let points_api = interaction::require_player_experience().ok()?;
    let transaction = player_transactions::require_archive_level_transfers().ok()?;
    let player = entity.as_player()?;
    let balance = points_api.balance(&player)?;
    let host = HOST.get()?;
    let key = *super::KEY.get()?;
    let _lock = STORE_LOCK.try_lock().ok()?;
    let before = host.transfers.read(world, key)??;
    let mut store = Store::decode(&before)?;
    let root = store.canonical(id);
    if !accessible(world, entity, &store, id, tier, placed) || (tag.is_none() && root != id) {
        return None;
    }
    if tag.is_some() {
        let ctx = manual_context?;
        if !active(ctx) || !ctx.owner.matches(entity) || !store.live_context(world, ctx) {
            return None;
        }
        let index = only?;
        let expected = displayed_child(ctx, 0)?;
        if !same_stack(store.bags.get(&root)?.upgrades.get(index)?, &expected) {
            return None;
        }
    } else if !store.idle_upgrade_root(root) {
        return None;
    }

    let snapshot = host.transfers.snapshot(entity)?;
    let duplicate = |raw: &[u8]| stack_bag(raw).is_some_and(|(other, _)| other == id);
    if duplicate(&snapshot.cursor) {
        return None;
    }
    let cell = if let Some(placement) = placed {
        if snapshot.slots.iter().any(|raw| duplicate(raw)) {
            return None;
        }
        let cell =
            placed_transfer::live_carrier_snapshot(world, &store, id, tier, placement.position)?;
        if manual_context
            .and_then(|ctx| ctx.placed)
            .is_some_and(|session| {
                session.state != cell.state || session.incarnation != cell.incarnation
            })
        {
            return None;
        }
        let [x, y, z] = placement.position;
        Some((moddedmc_api::Pos { x, y, z }, cell))
    } else {
        if !unique_carrier(snapshot.slots.iter().cloned(), id, tier) {
            return None;
        }
        None
    };
    let mut members = if cell.is_some() {
        inception::members(&store, root)
    } else {
        inception::held_members(&store, root, &snapshot)
    };
    members.retain(|&member| member == root || no_foreign_carrier(world, None, member));
    let (upgrade, slot) = target.map_or((root, only), |(bag, slot)| (bag, Some(slot)));
    let Some((delta, next)) =
        plan_next_exchange(&mut store, &members, upgrade, slot, balance, tag, 0)
    else {
        return target.map(|_| 0);
    };
    if delta == 0 {
        return Some(next);
    }

    let slots: Vec<_> = snapshot
        .slots
        .iter()
        .enumerate()
        .map(|(slot, raw)| SlotEdit {
            slot: slot as u32,
            expected: raw,
            replacement: raw,
        })
        .collect();
    let bytes = store.encode()?;
    let edit = player_transactions::ArchiveEdit {
        key,
        expected: Some(&before),
        replacement: &bytes,
        slots: &slots,
        selected: Some(snapshot.selected),
        selected_after: None,
        cursor: Some(player_transactions::StackEdit {
            expected: &snapshot.cursor,
            replacement: &snapshot.cursor,
        }),
        item: None,
    };
    let cell = cell
        .as_ref()
        .map(|(position, cell)| player_transactions::CellEdit {
            position: *position,
            state: cell.state,
            incarnation: cell.incarnation,
            expected: Some(&cell.nbt),
            replacement_state: cell.state,
            replacement: Some(&cell.nbt),
        });
    transaction
        .compare_points(
            world,
            entity,
            edit,
            cell,
            balance,
            balance.checked_add(delta)?,
        )
        .then_some(next)
}

fn tick_automatic(
    world: World<'_>,
    entity: Entity<'_>,
    id: u64,
    tier: u8,
    placed: Option<&PlacedCarrier>,
) {
    let Some(store) = read(world) else { return };
    if store.canonical(id) != id {
        return;
    }
    let members = if placed.is_some() {
        inception::members(&store, id)
    } else {
        let Some(snapshot) = HOST.get().and_then(|host| host.transfers.snapshot(entity)) else {
            return;
        };
        inception::held_members(&store, id, &snapshot)
    };
    run_pumps(pump_slots(&store, &members), |target, repair| {
        if repair {
            mend_at(world, entity, id, tier, placed, target).is_some()
        } else {
            exchange_at(
                world,
                entity,
                (id, tier),
                (None, None),
                placed,
                Some(target),
                None,
            )
            .is_some()
        }
    });
}

fn pump_slots(store: &Store, members: &[u64]) -> Vec<(u64, usize)> {
    let mut result = Vec::new();
    for id in inception::upgrade_bags(members) {
        if let Some(bag) = store.bags.get(&id) {
            for (slot, raw) in bag.upgrades.iter().enumerate() {
                if raw.as_deref().and_then(Pump::decode).is_some() {
                    result.push((id, slot));
                }
            }
        }
    }
    result
}

// Each wrapper exchanges XP and then repairs before the next wrapper ticks
// (Core XpPumpUpgradeWrapper.java:48-67).
fn run_pumps(slots: Vec<(u64, usize)>, mut step: impl FnMut((u64, usize), bool) -> bool) {
    for target in slots {
        if !step(target, false) || !step(target, true) {
            break;
        }
    }
}

// A placed wrapper visits every nearby player before the next wrapper ticks.
// Keep the existing per-player stop on a failed guarded commit.
fn run_placed_pumps(
    slots: Vec<(u64, usize)>,
    mut players: Vec<i32>,
    mut step: impl FnMut((u64, usize), i32) -> bool,
) {
    for target in slots {
        players.retain(|&player| step(target, player));
    }
}

// Vanilla Mending repairs two durability per point, including half a point
// for odd damage. Preserve sub-durability fluid rather than wasting it.
fn mend_amount(bag: &mut Bag, damage: u32, max_points: u32) -> u32 {
    let mut remaining = damage.min(max_points * 2);
    let limit = tank::max_in_out(bag) / (RATIO / 2);
    let mut repaired = 0;
    for raw in bag.upgrades.iter_mut().flatten() {
        let Some(mut tank) = tank::Tank::decode(raw) else {
            continue;
        };
        if tank.fluid.as_deref() != Some(FLUID) || !tank.components.is_empty() {
            continue;
        }
        let count = remaining.min(limit).min(tank.amount / (RATIO / 2));
        if count == 0 {
            continue;
        }
        if tank.extract(FLUID, count * (RATIO / 2)) != count * (RATIO / 2) {
            continue;
        }
        if let Some(next) = tank.encode(raw) {
            *raw = next;
            repaired += count;
            remaining -= count;
        }
        if remaining == 0 {
            break;
        }
    }
    repaired
}

// Each wrapper runs its own repair attempt (Core XpPumpUpgradeWrapper.java:48-67,70-98).
fn plan_next_mend(
    store: &mut Store,
    members: &[u64],
    damage: u32,
    max_points: u32,
    start: usize,
    target: Option<(u64, usize)>,
) -> Option<(u32, usize)> {
    let mut ordinal = 0;
    for upgrade in inception::upgrade_bags(members) {
        let slots = store.bags.get(&upgrade)?.upgrades.len();
        for slot in 0..slots {
            ordinal += 1;
            if ordinal <= start
                || target.is_some_and(|wanted| wanted != (upgrade, slot))
                || !store.bags.get(&upgrade)?.upgrades[slot]
                    .as_deref()
                    .and_then(Pump::decode)
                    .is_some_and(|pump| pump.mend_items)
            {
                continue;
            }
            let mut repaired = 0;
            for source in inception::ordered(store, upgrade, members, inception::upgrades_enabled())
            {
                let remaining = damage.min(max_points * 2).saturating_sub(repaired);
                if remaining == 0 {
                    break;
                }
                repaired += mend_amount(store.bags.get_mut(&source)?, remaining, max_points);
            }
            if repaired > 0 {
                return Some((repaired, ordinal));
            }
        }
    }
    None
}

fn mend_at(
    world: World<'_>,
    entity: Entity<'_>,
    id: u64,
    tier: u8,
    placed: Option<&PlacedCarrier>,
    target: (u64, usize),
) -> Option<()> {
    use std::hash::BuildHasher;
    let config = CONFIG.get().copied().unwrap_or_default();
    if !config.mending_on {
        return Some(());
    }
    let host = HOST.get()?;
    let key = *super::KEY.get()?;
    let Ok(repair) = moddedmc_api::stacks::require_mending() else {
        return Some(());
    };
    let _lock = STORE_LOCK.try_lock().ok()?;
    let before = host.transfers.read(world, key)??;
    let mut store = Store::decode(&before)?;
    if !store.idle_upgrade_root(id) || !accessible(world, entity, &store, id, tier, placed) {
        return None;
    }
    let snapshot = host.transfers.snapshot(entity)?;
    let duplicate = |raw: &[u8]| stack_bag(raw).is_some_and(|(other, _)| other == id);
    if duplicate(&snapshot.cursor) {
        return None;
    }
    let cell = if let Some(placement) = placed {
        if snapshot.slots.iter().any(|raw| duplicate(raw)) {
            return None;
        }
        let cell =
            placed_transfer::live_carrier_snapshot(world, &store, id, tier, placement.position)?;
        let [x, y, z] = placement.position;
        Some((moddedmc_api::Pos { x, y, z }, cell))
    } else {
        if !unique_carrier(snapshot.slots.iter().cloned(), id, tier) {
            return None;
        }
        None
    };
    let candidates: Vec<_> = [usize::from(snapshot.selected), 36, 37, 38, 39, 40]
        .into_iter()
        .filter_map(|slot| {
            let raw = snapshot.slots.get(slot)?;
            let (damage, _) = repair.repair(raw, (config.max_xp_points_per_mending * 2) as i32)?;
            Some((slot, damage))
        })
        .collect();
    if candidates.is_empty() {
        return Some(());
    }
    let index =
        std::collections::hash_map::RandomState::new().hash_one(id) as usize % candidates.len();
    let (slot, damage) = candidates[index];
    let mut members = if placed.is_some() {
        inception::members(&store, id)
    } else {
        inception::held_members(&store, id, &snapshot)
    };
    members.retain(|&member| member == id || no_foreign_carrier(world, None, member));
    let Some((repaired, _)) = plan_next_mend(
        &mut store,
        &members,
        damage,
        config.max_xp_points_per_mending,
        0,
        Some(target),
    ) else {
        return Some(());
    };
    let mut replacement = snapshot.slots.clone();
    let (actual, after) = repair.repair(&replacement[slot], repaired as i32)?;
    if actual != repaired
        || single_item_id(&replacement[slot])
            .is_none_or(|id| single_item_id(&after).as_deref() != Some(id.as_str()))
    {
        return None;
    }
    replacement[slot] = after;
    transfers::commit_using(
        world,
        entity,
        host,
        key,
        Some(&before),
        &store,
        &snapshot,
        &replacement,
        None,
        None,
        cell.as_ref().map(|(position, cell)| {
            transfers::TransferGuard::Placed(player_transactions::CellEdit {
                position: *position,
                state: cell.state,
                incarnation: cell.incarnation,
                expected: Some(&cell.nbt),
                replacement_state: cell.state,
                replacement: Some(&cell.nbt),
            })
        }),
    )?
    .then_some(())
}

pub(super) fn tick(world: World<'_>, entity: Entity<'_>, id: u64, tier: u8) {
    tick_automatic(world, entity, id, tier, None);
}

pub(super) fn tick_placed(world: World<'_>) {
    let Some(host) = HOST.get() else { return };
    let Some(dimension) = world.dimension_id() else {
        return;
    };
    let Some(store) = read(world) else { return };
    let candidates: Vec<_> = store
        .placed
        .iter()
        .filter_map(|(&id, p)| {
            let (_, tier) = single_bag(&p.stack)?;
            (p.dimension == dimension
                && store.canonical(id) == id
                && inception::upgrade_bags(&inception::members(&store, id)).any(|member| {
                    store.bags.get(&member).is_some_and(|bag| {
                        bag.upgrades
                            .iter()
                            .flatten()
                            .any(|raw| Pump::decode(raw).is_some())
                    })
                })
                && pump::live_endpoint(world, &store, id, p))
            .then_some((id, tier, p))
        })
        .collect();
    if candidates.is_empty() {
        return;
    }
    let players = host.entities.players(world);
    for (id, tier, placement) in candidates {
        let slots = pump_slots(&store, &inception::members(&store, id));
        run_placed_pumps(slots, players.clone(), |target, player| {
            host.entities
                .with_entity(world, player, |entity| {
                    entity
                        .as_player()
                        .is_some_and(|p| in_range(p.position(), placement.position))
                        && exchange_at(
                            world,
                            entity,
                            (id, tier),
                            (None, None),
                            Some(placement),
                            Some(target),
                            None,
                        )
                        .is_some()
                        && mend_at(world, entity, id, tier, Some(placement), target).is_some()
                })
                .unwrap_or(false)
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inactive_pump_does_not_mask_a_later_pump() {
        let mut bag = Bag::new(3);
        let raw = marker(ID).unwrap();
        bag.upgrades[0] = Pump {
            direction: Direction::Off,
            ..Pump::default()
        }
        .encode(&raw);
        bag.upgrades[1] = Pump::default().encode(&raw);
        bag.upgrades[2] = marker(tank::ID);
        let mut store = Store::default();
        store.bags.insert(1, bag);
        assert_eq!(
            plan_next_exchange(&mut store, &[1], 1, Some(0), 200, None, 0),
            None
        );
        assert_eq!(
            plan_next_exchange(&mut store, &[1], 1, None, 200, None, 0),
            Some((-40, 2))
        );
        assert_eq!(
            plan_next_exchange(&mut store, &[1], 1, Some(0), 160, Some(STORE_ALL), 0),
            Some((-160, 1))
        );
    }

    #[test]
    fn later_pumps_use_updated_balance_and_each_runs_once() {
        let mut bag = Bag::new(4);
        let raw = marker(ID).unwrap();
        bag.upgrades[0] = Pump::default().encode(&raw);
        bag.upgrades[1] = Pump::default().encode(&raw);
        bag.upgrades[2] = Pump {
            level: 5,
            ..Pump::default()
        }
        .encode(&raw);
        bag.upgrades[3] = marker(tank::ID);
        let mut store = Store::default();
        store.bags.insert(1, bag);
        assert_eq!(
            plan_next_exchange(&mut store, &[1], 1, None, 200, None, 0),
            Some((-40, 1))
        );
        assert_eq!(
            plan_next_exchange(&mut store, &[1], 1, None, 160, None, 1),
            Some((-50, 3))
        );
        assert_eq!(
            plan_next_exchange(&mut store, &[1], 1, None, 110, None, 3),
            None
        );
        let tank = tank::Tank::decode(store.bags[&1].upgrades[3].as_deref().unwrap()).unwrap();
        assert_eq!(tank.fluid.as_deref(), Some(FLUID));
        assert_eq!(tank.amount, 90 * RATIO);
    }

    #[test]
    fn vanilla_level_boundaries_and_direction() {
        assert_eq!(
            (points(15), points(16), points(30), points(31)),
            (315, 352, 1395, 1507)
        );
        assert_eq!(level_for(351), 15);
        assert_eq!(level_for(352), 16);
        let pump = Pump::default();
        assert_eq!(pump.requested(200, None), -40);
        assert_eq!(pump.requested(100, None), 0);
        assert_eq!(
            Pump {
                direction: Direction::Keep,
                ..pump
            }
            .requested(100, None),
            60
        );
    }

    #[test]
    fn whole_point_exchange_and_incompatible_fluid() {
        let mut bag = Bag::new(0);
        let raw = marker(tank::ID).unwrap();
        let mut state = tank::Tank::default();
        let cap = tank::capacity(&bag, &bag.upgrades);
        state.insert(FLUID, cap - 19, cap);
        bag.upgrades[0] = state.encode(&raw);
        assert_eq!(plan(&mut bag, -1, false), 0);
        assert_eq!(plan(&mut bag, 3, false), 3);
        assert_eq!(plan(&mut bag, -4, false), -3);
        let state = tank::Tank::decode(bag.upgrades[0].as_deref().unwrap()).unwrap();
        assert_eq!(state.amount, cap - 19);
        bag.upgrades[0] = tank::Tank {
            fluid: Some("minecraft:water".into()),
            amount: 1000,
            components: Vec::new(),
            slots: Default::default(),
            last_transfer: None,
        }
        .encode(&raw);
        assert_eq!(plan(&mut bag, -5, false), 0);
        assert_eq!(plan(&mut bag, 5, false), 0);
    }

    #[test]
    fn orb_fill_uses_whole_points_and_bypasses_pump_rate() {
        let mut bag = Bag::new(0);
        assert_eq!(fill_from_orb(&mut bag, 100), 0);
        let raw = marker(tank::ID).unwrap();
        bag.upgrades[0] = Some(raw.clone());
        assert_eq!(fill_from_orb(&mut bag, 100), 100);
        let cap = tank::capacity(&bag, &bag.upgrades);
        bag.upgrades[0] = tank::Tank {
            fluid: Some(FLUID.into()),
            amount: cap - 39,
            components: Vec::new(),
            slots: Default::default(),
            last_transfer: None,
        }
        .encode(&raw);
        assert_eq!(fill_from_orb(&mut bag, 100), 1);
        assert_eq!(fill_from_orb(&mut bag, 1), 0);
        let saved = tank::Tank::decode(bag.upgrades[0].as_deref().unwrap()).unwrap();
        assert_eq!(saved.amount, cap - 19);
    }

    #[test]
    fn automatic_rate_and_manual_levels_survive_legacy_settings() {
        let mut pump: Pump = serde_json::from_str(r#"{"direction":"Input","level":10}"#).unwrap();
        assert_eq!(pump.store_levels, 1);
        assert_eq!(pump.take_levels, 1);
        assert!(pump.mend_items);
        assert!(pump.edit(MEND));
        assert!(!pump.mend_items);
        assert!(pump.edit(STORE_COUNT));
        assert!(pump.edit(TAKE_COUNT));
        assert_eq!(
            pump.requested(points(10), Some(STORE_LEVEL)),
            points(8) - points(10)
        );
        assert_eq!(
            pump.requested(points(10), Some(TAKE_LEVEL)),
            points(12) - points(10)
        );
        let raw = marker(ID).unwrap();
        assert_eq!(Pump::decode(&pump.encode(&raw).unwrap()), Some(pump));
        let mut bag = Bag::new(0);
        bag.upgrades[0] = marker(tank::ID);
        assert_eq!(plan(&mut bag, -100, true), -50);
        assert_eq!(plan(&mut bag, -100, false), -100);
        assert_eq!(plan(&mut bag, 100, true), 50);
    }

    #[test]
    fn mending_uses_half_point_precision_and_preserves_other_fluids() {
        let mut bag = Bag::new(2);
        let raw = marker(tank::ID).unwrap();
        let mut water = tank::Tank::default();
        water.insert("minecraft:water", 1000, 12000);
        bag.upgrades[0] = water.encode(&raw);
        let mut xp = tank::Tank::default();
        xp.insert(FLUID, 119, 12000);
        bag.upgrades[1] = xp.encode(&raw);
        assert_eq!(mend_amount(&mut bag, 40, 5), 10);
        assert_eq!(mend_amount(&mut bag, 1, 5), 1);
        assert_eq!(mend_amount(&mut bag, 1, 5), 0);
        let amount = |slot: usize| {
            tank::Tank::decode(bag.upgrades[slot].as_deref().unwrap())
                .unwrap()
                .amount
        };
        assert_eq!(amount(0), 1000);
        assert_eq!(amount(1), 9);
    }

    #[test]
    fn each_enabled_mending_pump_repairs_once() {
        let mut bag = Bag::new(4);
        let raw = marker(ID).unwrap();
        bag.upgrades[0] = Pump::default().encode(&raw);
        bag.upgrades[1] = Pump {
            mend_items: false,
            ..Pump::default()
        }
        .encode(&raw);
        bag.upgrades[2] = Pump::default().encode(&raw);
        bag.upgrades[3] = marker(tank::ID);
        assert_eq!(plan(&mut bag, -20, false), -20);
        let mut store = Store::default();
        store.bags.insert(1, bag);

        assert_eq!(
            plan_next_mend(&mut store, &[1], 30, 5, 0, None),
            Some((10, 1))
        );
        assert_eq!(
            plan_next_mend(&mut store, &[1], 20, 5, 1, None),
            Some((10, 3))
        );
        assert_eq!(plan_next_mend(&mut store, &[1], 10, 5, 3, None), None);
        let tank = tank::Tank::decode(store.bags[&1].upgrades[3].as_deref().unwrap()).unwrap();
        assert_eq!(tank.amount, 10 * RATIO);
    }

    #[test]
    fn each_pump_repairs_before_the_next_pump_withdraws_xp() {
        let mut bag = Bag::new(3);
        let raw = marker(ID).unwrap();
        bag.upgrades[0] = Pump::default().encode(&raw);
        bag.upgrades[1] = Pump {
            direction: Direction::Output,
            level: 20,
            ..Pump::default()
        }
        .encode(&raw);
        bag.upgrades[2] = marker(tank::ID);
        let mut store = Store::default();
        store.bags.insert(1, bag);
        let mut balance = 165;
        let mut repaired = 0;
        run_pumps(pump_slots(&store, &[1]), |(id, slot), repair| {
            if repair {
                if let Some((amount, _)) =
                    plan_next_mend(&mut store, &[1], 10 - repaired, 5, 0, Some((id, slot)))
                {
                    repaired += amount;
                }
            } else if let Some((delta, _)) =
                plan_next_exchange(&mut store, &[1], id, Some(slot), balance, None, 0)
            {
                balance += delta;
            }
            true
        });
        assert_eq!(repaired, 10);
        assert_eq!(balance, 160);
        let tank = tank::Tank::decode(store.bags[&1].upgrades[2].as_deref().unwrap()).unwrap();
        assert_eq!(tank.amount, 0);
    }

    #[test]
    fn placed_pumps_visit_both_players_before_the_next_pump() {
        let mut bag = Bag::new(3);
        let raw = marker(ID).unwrap();
        bag.upgrades[0] = Pump::default().encode(&raw);
        bag.upgrades[1] = Pump {
            direction: Direction::Output,
            level: 20,
            ..Pump::default()
        }
        .encode(&raw);
        bag.upgrades[2] = marker(tank::ID);
        let mut store = Store::default();
        store.bags.insert(1, bag);
        let mut balances = [200, 200];
        run_placed_pumps(
            pump_slots(&store, &[1]),
            vec![0, 1],
            |(id, slot), player| {
                let balance = &mut balances[player as usize];
                if let Some((delta, _)) =
                    plan_next_exchange(&mut store, &[1], id, Some(slot), *balance, None, 0)
                {
                    *balance += delta;
                }
                true
            },
        );
        assert!(balances[0] > 200);
        assert_eq!(balances.iter().sum::<i32>(), 400);
        let tank = tank::Tank::decode(store.bags[&1].upgrades[2].as_deref().unwrap()).unwrap();
        assert_eq!(tank.amount, 0);
    }

    #[test]
    fn maximum_xp_balance_does_not_saturate_level_search() {
        let max_level = level_for(i32::MAX);
        assert!(exact_points(max_level) <= i64::from(i32::MAX));
        assert!(exact_points(max_level + 1) > i64::from(i32::MAX));
        assert!(Pump::default().requested(i32::MAX, Some(STORE_LEVEL)) < 0);
    }

    #[test]
    fn automatic_transfer_rate_is_independent_of_saturated_capacity() {
        let mut bag = Bag::new(2);
        bag.upgrades[0] = marker(tank::ID);
        bag.upgrades[1] = marker("sophisticatedbackpacks:stack_upgrade_omega_tier");
        assert_eq!(tank::capacity(&bag, &bag.upgrades), i32::MAX as u32);
        assert!(tank::max_in_out(&bag) > i32::MAX as u32 / 200);
        assert_eq!(plan(&mut bag, -1_000_000, true), -1_000_000);
    }

    #[test]
    fn nearby_players_use_inflated_block_box_and_take_all_stops_at_release_limit() {
        let pos = |x, y, z| moddedmc_api::Position {
            x,
            y,
            z,
            ..Default::default()
        };
        assert!(in_range(pos(-3., 3.999, 3.999), [0, 0, 0]));
        assert!(!in_range(pos(-3.01, 0., 0.), [0, 0, 0]));
        assert!(!in_range(pos(0., 4., 0.), [0, 0, 0]));
        assert_eq!(
            Pump::default().requested(points(10_000) - 1, Some(TAKE_ALL)),
            1
        );
        assert_eq!(Pump::default().requested(points(10_000), Some(TAKE_ALL)), 0);
    }
}
