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

// Released BatteryIOSlot checks one simulated FE in the selected direction.
// The service guarantees simulation has no replacement or world/inventory write.
pub(super) fn accepts_directional(slot: usize, raw: &[u8]) -> bool {
    if slot >= 2 {
        return false;
    }
    single_item_id(raw)
        .and_then(|id| item_energy::for_item(&id))
        .and_then(|provider| provider.transfer(raw, 1, slot == 1, true))
        .is_some_and(|(moved, replacement)| moved == 1 && replacement.is_none())
}

// Only the additional linked child route needs to prove the exact live wrapper
// behind the two displayed item slots. Keep the original root/ordinary child
// behavior and the existing external energy restrictions unchanged.
pub(super) fn linked_guest_preimage(store: &Store, ctx: Context, slot: usize) -> bool {
    !guest_linked_battery(ctx, ctx.page)
        || (guest_linked_child_consent(store, ctx)
            && store
                .bags
                .get(&store.canonical(ctx.bag))
                .and_then(|bag| bag.upgrades.get(slot))
                .is_some_and(|raw| displayed_cooking_wrapper(ctx, slot, raw)))
}

// Called only after the actual archive (and player, where applicable) commit,
// while the existing native menu and STORE_LOCK are held. This is not a new
// payment: the exact wrapper/projection follows the committed record.
pub(super) fn linked_guest_committed(
    ctx: Context,
    slot: usize,
    raw: Vec<u8>,
    state: &Battery,
    cap: u32,
) {
    if let Ok(mut views) = ACTIVE.lock()
        && let Some(view) = views.get_mut(&ctx.root().0).filter(|v| v.context == ctx)
        && let Some(wrapper) = view.bag.as_mut().and_then(|bag| bag.upgrades.get_mut(slot))
    {
        *wrapper = Some(raw);
        view.projection = screen(state, cap);
    }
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
    if !ACTIVE.has_entries() {
        return;
    }
    let Some(host) = HOST.get() else { return };
    let Some(&kind) = KIND.get() else { return };
    let contexts: Vec<_> = ACTIVE
        .lock()
        .map(|active| {
            if active.is_empty() {
                return Vec::new();
            }
            active
                .values()
                .map(|v| v.context)
                .filter(|ctx| index(ctx.page).is_some())
                .collect()
        })
        .unwrap_or_default();
    for ctx in contexts {
        if !resource_view_live(world, host, ctx) {
            continue;
        }
        let Some(slot) = index(ctx.page) else {
            continue;
        };
        let Some((before, mut state, cap, max_rate)) = (|| {
            let _lock = STORE_LOCK.lock().ok()?;
            let store = read_shared(world)?;
            if !active(ctx)
                || !store.live_context(world, ctx)
                || !linked_guest_preimage(&store, ctx, slot)
            {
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
                if !active(ctx)
                    || !store.live_context(world, ctx)
                    || !linked_guest_preimage(&store, ctx, slot)
                {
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
                let published = guest_linked_battery(ctx, ctx.page).then(|| after.clone());
                bag.upgrades[slot] = Some(after);
                if !write(world, &store) {
                    return false;
                }
                if let Some(raw) = published {
                    linked_guest_committed(ctx, slot, raw, &state, cap);
                }
                true
            },
        );
    }
}
