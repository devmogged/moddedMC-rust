//! Persistent two-slot battery. Energy providers propose a replacement item;
//! the battery balance and both container slots are saved as one record.
use super::*;
use moddedmc_api::services::item_energy;

pub(super) const FIRST_PAGE: u8 = 54;
pub(super) const ID: &str = "sophisticatedbackpacks:battery_upgrade";
const KEY: &str = "sophisticatedbackpacks:battery";

#[derive(Clone, Copy, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Config {
    energy_per_slot_row: u32,
    max_input_output: u32,
    stack_multiplier_ratio: f64,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            energy_per_slot_row: 10_000,
            max_input_output: 20,
            stack_multiplier_ratio: 1.0,
        }
    }
}

impl Config {
    fn valid(&self) -> bool {
        (500..=50_000).contains(&self.energy_per_slot_row)
            && (1..=1000).contains(&self.max_input_output)
            && (0.0..=5.0).contains(&self.stack_multiplier_ratio)
    }

    fn capacity(&self, bag: &Bag) -> u32 {
        scaled(bag, self.energy_per_slot_row, self.stack_multiplier_ratio)
    }

    fn capacity_for(&self, rows: u64, base: u32) -> u32 {
        scaled_for(
            rows,
            base,
            self.energy_per_slot_row,
            self.stack_multiplier_ratio,
        )
    }

    fn rate(&self, bag: &Bag) -> u32 {
        scaled(bag, self.max_input_output, self.stack_multiplier_ratio)
    }
}

static CONFIG: std::sync::OnceLock<Config> = std::sync::OnceLock::new();

pub(super) fn configure() {
    CONFIG.get_or_init(
        || match std::fs::read(moddedmc_api::data_dir().join("battery.json")) {
            Ok(bytes) => serde_json::from_slice::<Config>(&bytes)
                .ok()
                .filter(Config::valid)
                .unwrap_or_else(|| {
                    moddedmc_api::warn("Backpacks: invalid battery.json; using release defaults");
                    Config::default()
                }),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Config::default(),
            Err(_) => {
                moddedmc_api::warn("Backpacks: cannot read battery.json; using release defaults");
                Config::default()
            }
        },
    );
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
pub(super) struct Battery {
    pub stored: u32,
    pub slots: [Stack; 2],
}

pub(super) fn index(page: u8) -> Option<usize> {
    page.checked_sub(FIRST_PAGE)
        .filter(|&i| i < MAX_UPGRADES)
        .map(usize::from)
}

impl Battery {
    pub fn decode(raw: &[u8]) -> Option<Self> {
        if single_item_id(raw).as_deref() != Some(ID) {
            return None;
        }
        let state = match tank::field(raw, KEY)? {
            None => Self::default(),
            Some(Value::ByteArray(bytes)) => {
                let bytes: Vec<_> = bytes.iter().map(|&v| v as u8).collect();
                serde_json::from_slice::<Self>(&bytes).ok()?
            }
            _ => return None,
        };
        (state.stored <= i32::MAX as u32
            && state
                .slots
                .iter()
                .flatten()
                .all(|s| single_item_id(s).is_some()))
        .then_some(state)
    }

    pub fn encode(&self, raw: &[u8]) -> Stack {
        let bytes = serde_json::to_vec(self).ok()?;
        tank::set_field(
            raw,
            KEY,
            Value::ByteArray(fastnbt::ByteArray::new(
                bytes.into_iter().map(|v| v as i8).collect(),
            )),
        )
    }

    pub fn process(
        &mut self,
        cap: u32,
        rate: u32,
        transfer: impl Fn(&[u8], u32, bool) -> Option<(u32, Vec<u8>)>,
    ) -> bool {
        let mut changed = false;
        for slot in 0..2 {
            let receiving = slot == 1;
            let limit = rate.min(if receiving {
                self.stored
            } else {
                cap.saturating_sub(self.stored)
            });
            if limit == 0 {
                continue;
            }
            let Some(raw) = self.slots[slot].as_deref() else {
                continue;
            };
            let Some((moved, after)) = transfer(raw, limit, receiving) else {
                continue;
            };
            if moved == 0
                || moved > limit
                || single_item_id(raw).is_none()
                || single_item_id(raw) != single_item_id(&after)
            {
                continue;
            }
            if receiving {
                self.stored -= moved;
            } else {
                self.stored += moved;
            }
            self.slots[slot] = Some(after);
            changed = true;
        }
        changed
    }

    fn process_ticks(
        &mut self,
        cap: u32,
        rate: u32,
        ticks: u8,
        transfer: impl Fn(&[u8], u32, bool) -> Option<(u32, Vec<u8>)>,
    ) -> bool {
        let mut changed = false;
        for _ in 0..ticks {
            if !self.process(cap, rate, &transfer) {
                break;
            }
            changed = true;
        }
        changed
    }
}

pub(super) fn accepts(raw: &[u8]) -> bool {
    single_item_id(raw)
        .and_then(|id| item_energy::for_item(&id))
        .and_then(|provider| provider.inspect(raw))
        .is_some()
}

fn transfer(raw: &[u8], amount: u32, receive: bool) -> Option<(u32, Vec<u8>)> {
    let id = single_item_id(raw)?;
    let provider = item_energy::for_item(&id)?;
    let (moved, next) = provider.transfer(raw, amount.try_into().ok()?, receive, false)?;
    Some((moved.try_into().ok()?, next?))
}

fn scaled(bag: &Bag, per_row: u32, ratio: f64) -> u32 {
    let columns = if bag.items.len() <= 81 { 9 } else { 12 };
    scaled_for(
        bag.items.len().div_ceil(columns) as u64,
        stack_effects::base_limit(&bag.upgrades),
        per_row,
        ratio,
    )
}

fn scaled_for(rows: u64, base: u32, per_row: u32, ratio: f64) -> u32 {
    // Core InventoryHandler derives the multiplier using float division.
    let multiplier = 1.0 + ratio * (f64::from(base as f32 / 64.0) - 1.0);
    (rows as f64 * f64::from(per_row) * multiplier).clamp(0.0, f64::from(i32::MAX)) as u32
}

pub(super) fn capacity(bag: &Bag) -> u32 {
    CONFIG.get().copied().unwrap_or_default().capacity(bag)
}

pub(super) fn capacity_for(rows: u64, base: u32) -> u32 {
    CONFIG
        .get()
        .copied()
        .unwrap_or_default()
        .capacity_for(rows, base)
}

pub(super) fn rate(bag: &Bag) -> u32 {
    CONFIG.get().copied().unwrap_or_default().rate(bag)
}

// shortcut: carried backpacks need a world-aware transactional item energy
// provider. Placed backpacks use the stationary energy service instead.
/// Both item slots and the FE balance belong to the same upgrade record.
pub(super) fn process_bag(bag: &mut Bag) -> bool {
    process_bag_except(bag, None)
}

pub(super) fn process_bag_except(bag: &mut Bag, excluded: Option<usize>) -> bool {
    let cap = capacity(bag);
    let max_rate = rate(bag);
    let mut changed = false;
    for (index, raw) in bag.upgrades.iter_mut().enumerate() {
        if excluded == Some(index) {
            continue;
        }
        let Some(raw) = raw else { continue };
        let Some(mut state) = Battery::decode(raw) else {
            continue;
        };
        // Closed bags are visited once per five ticks. Replay the individual
        // pure proposals so item-specific per-call limits still apply and the
        // input/output order remains the same as the open battery screen.
        if state.process_ticks(cap, max_rate, 5, transfer)
            && let Some(next) = state.encode(raw)
        {
            *raw = next;
            changed = true;
        }
    }
    changed
}

pub(super) fn access() -> Vec<Access> {
    let mut access = vec![
        Access {
            take: false,
            insert: false
        };
        SLOTS
    ];
    access[..2].fill(Access {
        take: true,
        insert: true,
    });
    access
}

pub(super) fn screen(state: &Battery, capacity: u32) -> Vec<Stack> {
    let mut stacks = vec![None; SLOTS];
    stacks[..2].clone_from_slice(&state.slots);
    stacks[45] = marker("minecraft:arrow");
    stacks[13] = processing::icon(
        "minecraft:redstone",
        &format!("{} / {} FE", state.stored, capacity),
    );
    stacks
}

pub(super) fn tick(world: World<'_>) {
    let Some(host) = HOST.get() else { return };
    let Some(&kind) = KIND.get() else { return };
    let contexts: Vec<_> = ACTIVE
        .lock()
        .map(|active| {
            active
                .values()
                .map(|v| v.context)
                .filter(|ctx| index(ctx.page).is_some())
                .collect()
        })
        .unwrap_or_default();
    for ctx in contexts {
        if !host
            .entities
            .with_entity(world, ctx.owner.entity, |e| {
                ctx.owner.matches(e)
                    && authorized_context(world, e, ctx)
                    && (ctx.placed.is_some() || {
                        let (id, tier) = ctx.root();
                        nerfs::active_carrier(e, id, tier)
                    })
            })
            .unwrap_or(false)
        {
            continue;
        }
        let Some(slot) = index(ctx.page) else {
            continue;
        };
        let Some((before, mut state, cap, max_rate)) = (|| {
            let _lock = STORE_LOCK.lock().ok()?;
            let store = read(world)?;
            if !active(ctx) || !store.live_context(world, ctx) {
                return None;
            }
            let bag = store.bags.get(&store.canonical(ctx.bag))?;
            let raw = bag.upgrades.get(slot)?.as_ref()?;
            Some((raw.clone(), Battery::decode(raw)?, capacity(bag), rate(bag)))
        })() else {
            continue;
        };
        if !state.process(cap, max_rate, transfer) {
            continue;
        }
        let Some(after) = state.encode(&before) else {
            continue;
        };
        host.menus.mutate(
            world,
            kind,
            ctx.menu,
            &access(),
            &screen(&state, cap),
            || {
                let Ok(_lock) = STORE_LOCK.lock() else {
                    return false;
                };
                let Some(mut store) = read(world) else {
                    return false;
                };
                if !active(ctx) || !store.live_context(world, ctx) {
                    return false;
                }
                let Some(bag) = store.recipe_bag_mut(ctx) else {
                    return false;
                };
                if capacity(bag) != cap
                    || rate(bag) != max_rate
                    || !same_stack(&bag.upgrades[slot], &Some(before.clone()))
                {
                    return false;
                }
                bag.upgrades[slot] = Some(after);
                write(world, &store)
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(amount: i32) -> Vec<u8> {
        tank::set_field(
            &marker("test:cell").unwrap(),
            "test:energy",
            Value::Int(amount),
        )
        .unwrap()
    }

    fn amount(raw: &[u8]) -> u32 {
        match tank::field(raw, "test:energy").unwrap().unwrap() {
            Value::Int(n) => n as u32,
            _ => panic!("invalid test cell"),
        }
    }

    fn proposal(raw: &[u8], limit: u32, receive: bool) -> Option<(u32, Vec<u8>)> {
        let before = amount(raw);
        let moved = limit.min(if receive { 100 - before } else { before });
        Some((
            moved,
            item(if receive {
                before + moved
            } else {
                before - moved
            } as i32),
        ))
    }

    #[test]
    fn partial_transfer_conserves_energy_and_persists() {
        let raw = marker(ID).unwrap();
        let mut battery = Battery {
            stored: 10,
            slots: [Some(item(7)), Some(item(95))],
        };
        assert!(battery.process(100, 20, proposal));
        assert_eq!(battery.stored, 12);
        assert_eq!(amount(battery.slots[0].as_deref().unwrap()), 0);
        assert_eq!(amount(battery.slots[1].as_deref().unwrap()), 100);
        let encoded = battery.encode(&raw).unwrap();
        assert_eq!(Battery::decode(&encoded), Some(battery.clone()));
        assert!(!battery.process(100, 20, proposal));
    }

    #[test]
    fn rejects_overreported_and_wrong_identity_proposals() {
        let mut battery = Battery {
            stored: 95,
            slots: [Some(item(50)), None],
        };
        let before = battery.clone();
        assert!(!battery.process(100, 20, |_, limit, _| Some((limit + 1, item(0)))));
        assert!(!battery.process(100, 20, |_, _, _| Some((1, marker("test:other").unwrap()))));
        assert_eq!(battery, before);
    }

    #[test]
    fn closed_processing_preserves_each_ticks_provider_limit() {
        let mut battery = Battery {
            stored: 0,
            slots: [Some(item(100)), Some(item(0))],
        };
        let limited = |raw: &[u8], limit: u32, receive: bool| proposal(raw, limit.min(3), receive);
        let mut open = battery.clone();
        for _ in 0..5 {
            assert!(open.process(100, 20, limited));
        }
        assert!(battery.process_ticks(100, 20, 5, limited));
        assert_eq!(battery.stored, open.stored);
        for (actual, expected) in battery.slots.iter().zip(&open.slots) {
            assert!(same_stack(actual, expected));
        }
        assert_eq!(amount(battery.slots[0].as_deref().unwrap()), 85);
        assert_eq!(amount(battery.slots[1].as_deref().unwrap()), 15);
    }

    #[test]
    fn capacity_and_rate_scale_with_rows_and_stack_upgrade() {
        let mut bag = Bag::new(5);
        assert_eq!(capacity(&bag), 100_000);
        assert_eq!(rate(&bag), 200);
        bag.upgrades[0] = marker("sophisticatedbackpacks:stack_upgrade_starter_tier");
        assert_eq!(capacity(&bag), 150_000);
        assert_eq!(rate(&bag), 300);
    }

    #[test]
    fn configured_transfer_rate_scales_without_changing_capacity() {
        let mut bag = Bag::new(5);
        let config: Config = serde_json::from_str(r#"{"maxInputOutput":100}"#).unwrap();
        assert!(config.valid());
        assert_eq!(config.rate(&bag), 1000);
        assert_eq!(capacity(&bag), 100_000);
        bag.upgrades[0] = marker("sophisticatedbackpacks:stack_upgrade_starter_tier");
        assert_eq!(config.rate(&bag), 1500);
        assert_eq!(capacity(&bag), 150_000);
        for (value, valid) in [(0, false), (1, true), (1000, true), (1001, false)] {
            let config = Config {
                max_input_output: value,
                ..Config::default()
            };
            assert_eq!(config.valid(), valid);
        }
        let empty: Config = serde_json::from_str("{}").unwrap();
        assert_eq!(empty.rate(&bag), 300);
    }

    #[test]
    fn configured_stack_ratio_scales_capacity_rate_and_candidate_limits() {
        let mut bag = Bag::new(5);
        bag.upgrades[0] = marker("sophisticatedbackpacks:stack_upgrade_starter_tier");
        for (ratio, cap, rate) in [
            (0.0, 100_000, 200),
            (0.5, 125_000, 250),
            (1.0, 150_000, 300),
            (2.0, 200_000, 400),
        ] {
            let config: Config =
                serde_json::from_str(&format!(r#"{{"stackMultiplierRatio":{ratio}}}"#)).unwrap();
            assert!(config.valid());
            assert_eq!(config.capacity(&bag), cap);
            assert_eq!(config.rate(&bag), rate);
            assert_eq!(config.capacity_for(10, 96), cap);
            assert_eq!(config.capacity_for(10, 64), 100_000);
        }
        let config = Config {
            stack_multiplier_ratio: 5.0,
            ..Config::default()
        };
        assert!(config.valid());
        assert_eq!(config.capacity_for(10, i32::MAX as u32), i32::MAX as u32);
        assert_eq!(config.capacity_for(10, 8), 0);
        for ratio in [-0.1, 5.1, f64::NAN] {
            assert!(
                !Config {
                    stack_multiplier_ratio: ratio,
                    ..config
                }
                .valid()
            );
        }
    }

    #[test]
    fn omega_battery_scaling_matches_java_float_multiplier() {
        let mut bag = Bag::new(5);
        bag.upgrades[0] = marker("sophisticatedbackpacks:stack_upgrade_omega_tier");
        let config = Config {
            stack_multiplier_ratio: 0.0001,
            max_input_output: 1000,
            ..Config::default()
        };
        assert_eq!(config.capacity(&bag), 335_644_310);
        assert_eq!(config.capacity_for(10, i32::MAX as u32), 335_644_310);
        assert_eq!(config.rate(&bag), 33_564_431);
    }

    #[test]
    fn configured_capacity_limits_input_without_changing_rate() {
        let mut bag = Bag::new(5);
        let config: Config = serde_json::from_str(r#"{"energyPerSlotRow":500}"#).unwrap();
        assert!(config.valid());
        assert_eq!(config.capacity(&bag), 5_000);
        assert_eq!(config.rate(&bag), 200);
        bag.upgrades[0] = marker("sophisticatedbackpacks:stack_upgrade_starter_tier");
        assert_eq!(config.capacity(&bag), 7_500);
        assert_eq!(config.capacity_for(10, 96), 7_500);
        assert_eq!(config.capacity_for(10, 64), 5_000);
        assert_eq!(config.rate(&bag), 300);
        let mut battery = Battery {
            stored: 7_490,
            slots: [Some(item(100)), None],
        };
        assert!(battery.process(config.capacity(&bag), config.rate(&bag), proposal));
        assert_eq!(battery.stored, 7_500);
        assert_eq!(amount(battery.slots[0].as_deref().unwrap()), 90);
        assert!(!battery.process(config.capacity(&bag), config.rate(&bag), proposal));
        for (value, valid) in [(499, false), (500, true), (50_000, true), (50_001, false)] {
            assert_eq!(
                Config {
                    energy_per_slot_row: value,
                    ..Config::default()
                }
                .valid(),
                valid
            );
        }
        let empty: Config = serde_json::from_str("{}").unwrap();
        assert_eq!(empty.capacity(&bag), 150_000);
    }
}
