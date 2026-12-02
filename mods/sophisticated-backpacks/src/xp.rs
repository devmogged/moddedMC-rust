//! Experience pump: the tank is the sole stored XP balance.
use super::*;

pub(super) const ID: &str = "sophisticatedbackpacks:xp_pump_upgrade";
pub(super) const FLUID: &str = "sophisticatedcore:xp_still";
const RATIO: u32 = 20;
const ALL_LEVELS: u32 = 10_000;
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
const MENDING_LIMIT: u32 = 5 * RATIO;
const MB_PER_DURABILITY: u32 = RATIO / 2;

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
    pub mend: bool,
}

impl Default for Pump {
    fn default() -> Self {
        Self {
            direction: Direction::Input,
            level: 10,
            store_levels: 1,
            take_levels: 1,
            mend: true,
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
            MEND => self.mend = !self.mend,
            _ => return false,
        }
        true
    }

    fn requested(self, balance: i32, tag: Option<u64>) -> i32 {
        match tag {
            Some(STORE_ALL) => -balance,
            Some(TAKE_ALL) => (points(ALL_LEVELS) - balance).max(0),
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
        tank::transfer_limit(bag)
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

pub(super) fn controls(pump: Pump) -> [(u8, u64, &'static str, String); 12] {
    [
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
        (
            16,
            MEND,
            if pump.mend {
                "minecraft:lime_dye"
            } else {
                "minecraft:gray_dye"
            },
            format!(
                "Mend equipped items: {}",
                if pump.mend { "On" } else { "Off" }
            ),
        ),
    ]
}

fn mending_budget(bag: &Bag) -> u32 {
    bag.upgrades
        .iter()
        .flatten()
        .filter_map(|raw| tank::Tank::decode(raw))
        .filter(|tank| tank.fluid.as_deref() == Some(FLUID))
        .fold(0u32, |total, tank| total.saturating_add(tank.amount))
        .min(MENDING_LIMIT)
}

fn debit_mending(bag: &mut Bag, restored: u32) -> Option<()> {
    let mut cost = restored.checked_mul(MB_PER_DURABILITY)?;
    if cost == 0 || cost > mending_budget(bag) {
        return None;
    }
    let mut upgrades = bag.upgrades.clone();
    for raw in upgrades.iter_mut().flatten() {
        let Some(mut state) = tank::Tank::decode(raw) else {
            continue;
        };
        let moved = state.extract(FLUID, cost);
        if moved > 0 {
            *raw = state.encode(raw)?;
            cost -= moved;
        }
        if cost == 0 {
            bag.upgrades = upgrades;
            return Some(());
        }
    }
    None
}

/// Propose native Mending only against equipment and the two held items.
/// The tank debit and exact equipment replacement share the archive journal.
pub(super) fn mend(world: World<'_>, entity: Entity<'_>, id: u64, tier: u8) -> Option<bool> {
    use std::hash::{BuildHasher, RandomState};
    let host = HOST.get()?;
    let key = *super::KEY.get()?;
    let repair = moddedmc_api::stacks::require_mending().ok()?;
    if !closed_root(host, entity, id)? {
        return None;
    }
    let _lock = STORE_LOCK.try_lock().ok()?;
    if ACTIVE.lock().ok()?.contains_key(&id) {
        return None;
    }
    let before = host.transfers.read(world, key)??;
    let mut store = Store::decode(&before)?;
    if store.root_lockout(id, tier).is_some() || store.group_view(id, tier).is_some() {
        return None;
    }
    let bag = store.bags.get_mut(&id)?;
    if !bag
        .upgrades
        .iter()
        .flatten()
        .filter_map(|raw| Pump::decode(raw))
        .any(|pump| pump.mend)
    {
        return Some(false);
    }
    let max_damage = (mending_budget(bag) / MB_PER_DURABILITY) as i32;
    if max_damage == 0 {
        return Some(false);
    }
    let snapshot = host.transfers.snapshot(entity)?;
    if !unique_carrier(snapshot.slots.iter().cloned(), id, tier)
        || stack_bag(&snapshot.cursor).is_some_and(|(other, _)| other == id)
    {
        return None;
    }
    let candidates: Vec<_> = [usize::from(snapshot.selected), 36, 37, 38, 39, 40]
        .into_iter()
        .filter_map(|slot| {
            let raw = &snapshot.slots[slot];
            let item = single_item_id(raw)?;
            let (restored, after) = repair.repair(raw, max_damage)?;
            (single_item_id(&after).as_deref() == Some(item.as_str()))
                .then_some((slot, restored, after))
        })
        .collect();
    if candidates.is_empty() {
        return Some(false);
    }
    let index = RandomState::new().hash_one(id) as usize % candidates.len();
    let (slot, restored, after) = candidates.into_iter().nth(index)?;
    debit_mending(bag, restored)?;
    let mut replacement = snapshot.slots.clone();
    replacement[slot] = after;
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

pub(super) fn exchange(
    world: World<'_>,
    entity: Entity<'_>,
    id: u64,
    tier: u8,
    only: Option<usize>,
    tag: Option<u64>,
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
        if store.root_lockout(id, tier).is_some() || store.group_view(id, tier).is_some() {
            return None;
        }
        let bag = store.bags.get_mut(&id)?;
        let pump = bag
            .upgrades
            .iter()
            .enumerate()
            .filter(|(slot, _)| only.is_none_or(|wanted| wanted == *slot))
            .find_map(|(_, raw)| Pump::decode(raw.as_deref()?))?;
        let delta = plan(bag, pump.requested(balance, tag), tag.is_none());
        (delta != 0).then_some((before, store, delta))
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
        let max_level = level_for(i32::MAX);
        assert!(exact_points(max_level) <= i64::from(i32::MAX));
        assert!(exact_points(max_level + 1) > i64::from(i32::MAX));
        let pump = Pump::default();
        assert!(pump.requested(i32::MAX, Some(STORE_LEVEL)) < 0);
        assert_eq!(pump.requested(points(ALL_LEVELS), Some(TAKE_ALL)), 0);
        assert_eq!(pump.requested(0, Some(TAKE_ALL)), points(ALL_LEVELS));
        assert_eq!(pump.requested(i32::MAX, Some(TAKE_ALL)), 0);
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
    fn mending_debits_exact_fractional_xp_across_tanks() {
        let mut bag = Bag::new(2);
        let raw = marker(tank::ID).unwrap();
        let cap = tank::capacity(&bag, &bag.upgrades);
        for (slot, amount) in [(0, 7), (1, 25)] {
            let mut state = tank::Tank::default();
            state.insert(FLUID, amount, cap);
            bag.upgrades[slot] = state.encode(&raw);
        }
        assert_eq!(mending_budget(&bag), 32);
        let before = bag.upgrades.clone();
        assert!(debit_mending(&mut bag, 4).is_none());
        assert_eq!(bag.upgrades, before);
        assert_eq!(debit_mending(&mut bag, 3), Some(()));
        assert_eq!(mending_budget(&bag), 2);
        assert!(debit_mending(&mut bag, 1).is_none());
        let mut pump = Pump::default();
        assert!(pump.mend);
        assert!(pump.edit(MEND));
        let upgrade = marker(ID).unwrap();
        assert!(!Pump::decode(&pump.encode(&upgrade).unwrap()).unwrap().mend);
        let legacy: Pump = serde_json::from_str(
            r#"{"direction":"Input","level":10,"store_levels":1,"take_levels":1}"#,
        )
        .unwrap();
        assert!(legacy.mend);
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
    fn automatic_transfer_rate_is_independent_of_saturated_capacity() {
        let mut bag = Bag::new(2);
        bag.upgrades[0] = marker(tank::ID);
        bag.upgrades[1] = marker("sophisticatedbackpacks:stack_upgrade_omega_tier");
        assert_eq!(tank::capacity(&bag, &bag.upgrades), i32::MAX as u32);
        assert!(tank::transfer_limit(&bag) > i32::MAX as u32 / 200);
        assert_eq!(plan(&mut bag, -1_000_000, true), -1_000_000);
    }
}
