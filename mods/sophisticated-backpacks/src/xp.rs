//! Experience pump: the tank is the sole stored XP balance.
use super::*;

pub(super) const ID: &str = "sophisticatedbackpacks:xp_pump_upgrade";
pub(super) const FLUID: &str = "sophisticatedcore:xp_still";
const RATIO: u32 = 20;
const KEY: &str = "sophisticatedbackpacks:xp_pump";
pub(super) const FIRST_PAGE: u8 = 56;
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
        .filter(|&n| n < 7)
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

fn points(level: u32) -> i32 {
    let l = i64::from(level.min(100_000));
    let xp = match l {
        0..=15 => l * l + 6 * l,
        16..=30 => (5 * l * l - 81 * l + 720) / 2,
        _ => (9 * l * l - 325 * l + 4440) / 2,
    };
    xp.min(i64::from(i32::MAX)) as i32
}

fn level_for(balance: i32) -> u32 {
    // Bounded binary search; large balances never scan tens of thousands of levels.
    let (mut low, mut high) = (0u32, 100_000u32);
    while low < high {
        let mid = (low + high).div_ceil(2);
        if points(mid) <= balance {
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
    if store.group_view(id, tier).is_some() {
        return false;
    }
    match placed {
        None => store.root_lockout(id, tier).is_none() && has_bag(entity, id, tier),
        Some(placement) => {
            store.placed.get(&id) == Some(placement)
                && world.dimension_id() == Some(placement.dimension.as_str())
                && entity
                    .as_player()
                    .is_some_and(|p| in_range(p.position(), placement.position))
                && pump::loaded_placement(world, placement)
        }
    }
}

pub(super) fn exchange(
    world: World<'_>,
    entity: Entity<'_>,
    id: u64,
    tier: u8,
    only: Option<usize>,
    tag: Option<u64>,
) -> bool {
    exchange_at(world, entity, id, tier, only, tag, None)
}

fn exchange_at(
    world: World<'_>,
    entity: Entity<'_>,
    id: u64,
    tier: u8,
    only: Option<usize>,
    tag: Option<u64>,
    placed: Option<&PlacedCarrier>,
) -> bool {
    let (Ok(points_api), Ok(transaction)) = (
        interaction::require_player_experience(),
        interaction::require_player_experience_transaction(),
    ) else {
        return false;
    };
    let Some(player) = entity.as_player() else {
        return false;
    };
    let Some(balance) = points_api.balance(&player) else {
        return false;
    };
    let Some(host) = HOST.get() else {
        return false;
    };
    let Some(&key) = super::KEY.get() else {
        return false;
    };
    let Some((before, store, delta)) = (|| {
        let _lock = STORE_LOCK.lock().ok()?;
        let before = host.saved.read(&world, key)?;
        let mut store = Store::decode(&before)?;
        if !accessible(world, entity, &store, id, tier, placed) {
            return None;
        }
        if tag.is_none() && ACTIVE.lock().ok()?.contains_key(&id) {
            return None;
        }
        let members = if placed.is_some() {
            inception::members(&store, id)
        } else {
            let snapshot = host.transfers.snapshot(entity)?;
            if !unique_carrier(snapshot.slots.iter().cloned(), id, tier)
                || stack_bag(&snapshot.cursor).is_some_and(|(other, _)| other == id)
            {
                return None;
            }
            inception::held_members(&store, id, &snapshot)
        };
        for upgrade in inception::upgrade_bags(&members) {
            if only.is_some() && upgrade != id {
                continue;
            }
            let bag = store.bags.get(&upgrade)?;
            let Some(pump) = bag
                .upgrades
                .iter()
                .enumerate()
                .filter(|(slot, _)| only.is_none_or(|wanted| wanted == *slot))
                .find_map(|(_, raw)| Pump::decode(raw.as_deref()?))
            else {
                continue;
            };
            let requested = pump.requested(balance, tag);
            let mut delta = 0;
            for source in
                inception::ordered(&store, upgrade, &members, inception::upgrades_enabled())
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
                return Some((before, store, delta));
            }
        }
        None
    })() else {
        return false;
    };
    // The host holds the player's experience mutation lock, validates its
    // preimage and publishes the points only after this guarded commit.
    transaction.compare_with(&player, balance, delta, || {
        let Ok(_lock) = STORE_LOCK.try_lock() else {
            return false;
        };
        if host.saved.read(&world, key).as_deref() != Some(before.as_slice()) {
            return false;
        }
        write(world, &store)
    })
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
        if tank.fluid.as_deref() != Some(FLUID) {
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

fn component(stacks: moddedmc_api::stacks::ItemStacks, raw: &[u8], id: &str) -> Option<Value> {
    let bytes = stacks.component(raw, id)?;
    let mut values: HashMap<String, Value> = fastnbt::from_bytes(&bytes).ok()?;
    values.remove("value")
}

fn mending_damage(stacks: moddedmc_api::stacks::ItemStacks, raw: &[u8]) -> Option<u32> {
    // shortcut: needs host enchantment REPAIR_WITH_XP effect/repair-ratio
    // query for custom enchantments and data-driven changes to vanilla Mending.
    let Value::Compound(enchantments) = component(stacks, raw, "minecraft:enchantments")? else {
        return None;
    };
    if !matches!(enchantments.get("minecraft:mending"), Some(Value::Int(n)) if *n > 0) {
        return None;
    }
    let Value::Int(damage) = component(stacks, raw, "minecraft:damage")? else {
        return None;
    };
    let Value::Int(max_damage) = component(stacks, raw, "minecraft:max_damage")? else {
        return None;
    };
    (damage > 0 && damage <= max_damage).then_some(damage as u32)
}

fn repaired_stack(raw: &[u8], damage: u32) -> Stack {
    let mut fields = stack_fields(raw)?;
    let Value::Compound(components) = fields
        .entry("components".into())
        .or_insert_with(|| Value::Compound(HashMap::new()))
    else {
        return None;
    };
    components.remove("!minecraft:damage");
    components.insert(
        "minecraft:damage".into(),
        Value::Int(i32::try_from(damage).ok()?),
    );
    fastnbt::to_bytes(&fields).ok()
}

fn mend(
    world: World<'_>,
    entity: Entity<'_>,
    id: u64,
    tier: u8,
    placed: Option<&PlacedCarrier>,
) -> Option<bool> {
    use std::hash::BuildHasher;
    let config = CONFIG.get().copied().unwrap_or_default();
    if !config.mending_on {
        return None;
    }
    let host = HOST.get()?;
    let key = *super::KEY.get()?;
    let _lock = STORE_LOCK.try_lock().ok()?;
    if ACTIVE.lock().ok()?.contains_key(&id) {
        return None;
    }
    let before = host.transfers.read(world, key)??;
    let mut store = Store::decode(&before)?;
    if !accessible(world, entity, &store, id, tier, placed) {
        return None;
    }
    let snapshot = host.transfers.snapshot(entity)?;
    if placed.is_none()
        && (!unique_carrier(snapshot.slots.iter().cloned(), id, tier)
            || stack_bag(&snapshot.cursor).is_some_and(|(other, _)| other == id))
    {
        return None;
    }
    let candidates: Vec<_> = [usize::from(snapshot.selected), 36, 37, 38, 39, 40]
        .into_iter()
        .filter_map(|slot| {
            let raw = snapshot.slots.get(slot)?;
            Some((slot, mending_damage(host.stacks, raw)?))
        })
        .collect();
    if candidates.is_empty() {
        return None;
    }
    let index =
        std::collections::hash_map::RandomState::new().hash_one(id) as usize % candidates.len();
    let (slot, damage) = candidates[index];
    let members = if placed.is_some() {
        inception::members(&store, id)
    } else {
        inception::held_members(&store, id, &snapshot)
    };
    let mut repaired = 0;
    for upgrade in inception::upgrade_bags(&members) {
        if !store
            .bags
            .get(&upgrade)?
            .upgrades
            .iter()
            .flatten()
            .filter_map(|raw| Pump::decode(raw))
            .any(|p| p.mend_items)
        {
            continue;
        }
        for source in inception::ordered(&store, upgrade, &members, inception::upgrades_enabled()) {
            let remaining = damage
                .min(config.max_xp_points_per_mending * 2)
                .saturating_sub(repaired);
            if remaining == 0 {
                break;
            }
            repaired += mend_amount(
                store.bags.get_mut(&source)?,
                remaining,
                config.max_xp_points_per_mending,
            );
        }
        if repaired > 0 {
            break;
        }
    }
    if repaired == 0 {
        return None;
    }
    let mut replacement = snapshot.slots.clone();
    replacement[slot] = repaired_stack(&replacement[slot], damage - repaired)?;
    transfers::commit(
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
    )
}

pub(super) fn tick(world: World<'_>, entity: Entity<'_>, id: u64, tier: u8) {
    exchange(world, entity, id, tier, None, None);
    mend(world, entity, id, tier, None);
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
                && store.group_view(id, tier).is_none()
                && inception::upgrade_bags(&inception::members(&store, id)).any(|member| {
                    store.bags.get(&member).is_some_and(|bag| {
                        bag.upgrades
                            .iter()
                            .flatten()
                            .any(|raw| Pump::decode(raw).is_some())
                    })
                })
                && pump::loaded_placement(world, p))
            .then_some((id, tier, p))
        })
        .collect();
    if candidates.is_empty() {
        return;
    }
    let players = host.entities.players(world);
    for (id, tier, placement) in candidates {
        for &player in &players {
            host.entities.with_entity(world, player, |entity| {
                if entity
                    .as_player()
                    .is_some_and(|p| in_range(p.position(), placement.position))
                {
                    exchange_at(world, entity, id, tier, None, None, Some(placement));
                    mend(world, entity, id, tier, Some(placement));
                }
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
            slots: Default::default(),
            last_transfer: None,
        }
        .encode(&raw);
        assert_eq!(plan(&mut bag, -5, false), 0);
        assert_eq!(plan(&mut bag, 5, false), 0);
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
    fn repair_changes_only_damage_and_preserves_components() {
        let raw = fastnbt::to_bytes(&HashMap::from([
            ("id", Value::String("minecraft:diamond_pickaxe".into())),
            ("count", Value::Int(1)),
            (
                "components",
                Value::Compound(HashMap::from([
                    ("minecraft:damage".into(), Value::Int(3)),
                    (
                        "minecraft:enchantments".into(),
                        Value::Compound(HashMap::from([
                            ("minecraft:mending".into(), Value::Int(1)),
                            ("minecraft:efficiency".into(), Value::Int(5)),
                        ])),
                    ),
                ])),
            ),
        ]))
        .unwrap();
        let after = repaired_stack(&raw, 0).unwrap();
        let mut expected = stack_fields(&raw).unwrap();
        let Value::Compound(components) = expected.get_mut("components").unwrap() else {
            panic!("missing components");
        };
        components.insert("minecraft:damage".into(), Value::Int(0));
        assert_eq!(stack_fields(&after), Some(expected));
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
