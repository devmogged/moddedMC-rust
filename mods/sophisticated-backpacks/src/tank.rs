//! Fluid contents and the four container slots travel with the installed upgrade.
use super::*;
use moddedmc_api::services::item_fluid::{self, Fluid};

pub(super) const FIRST_PAGE: u8 = 44;
pub(super) const ID: &str = "sophisticatedbackpacks:tank_upgrade";
const KEY: &str = "sophisticatedbackpacks:tank";
pub(super) const BUCKET: u32 = 1000;
pub(super) const EXCHANGE: u64 = 540;

#[derive(Clone, Copy, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Config {
    capacity_per_slot_row: u32,
    stack_multiplier_ratio: f64,
    auto_fill_drain_container_cooldown: u64,
    max_input_output: u32,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            capacity_per_slot_row: 4000,
            stack_multiplier_ratio: 1.0,
            auto_fill_drain_container_cooldown: 20,
            max_input_output: 20,
        }
    }
}

static CONFIG: OnceLock<Config> = OnceLock::new();

pub(super) fn configure() {
    CONFIG.get_or_init(|| {
        let path = moddedmc_api::data_dir().join("tank.json");
        let parsed = match std::fs::read(path) {
            Ok(bytes) => serde_json::from_slice::<Config>(&bytes)
                .ok()
                .filter(Config::valid),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Config::default(),
            Err(_) => None,
        };
        parsed.unwrap_or_else(|| {
            moddedmc_api::warn("Backpacks: invalid tank.json; using release defaults");
            Config::default()
        })
    });
}

impl Config {
    fn valid(&self) -> bool {
        (500..=20000).contains(&self.capacity_per_slot_row)
            && (0.0..=5.0).contains(&self.stack_multiplier_ratio)
            && (1..=100).contains(&self.auto_fill_drain_container_cooldown)
            && (1..=1000).contains(&self.max_input_output)
    }

    fn scaled(self, rows: u64, base: u32, per_row: u32) -> u32 {
        // Core InventoryHandler computes the stack multiplier with float division.
        let multiplier = 1.0 + self.stack_multiplier_ratio * (f64::from(base as f32 / 64.0) - 1.0);
        (rows as f64 * f64::from(per_row) * multiplier).clamp(0.0, f64::from(i32::MAX)) as u32
    }
}

fn config() -> Config {
    CONFIG.get().copied().unwrap_or_default()
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
pub(super) struct Tank {
    pub fluid: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub components: Vec<u8>,
    pub amount: u32,
    pub slots: [Stack; 4],
    #[serde(default)]
    pub last_transfer: Option<u64>,
}

pub(super) fn index(page: u8) -> Option<usize> {
    page.checked_sub(FIRST_PAGE)
        .filter(|&i| i < MAX_UPGRADES)
        .map(usize::from)
}

// Vanilla custom_data is the lossless carrier for server-side mod components.
// An unknown NeoForge component cannot be decoded by the vanilla stack codec.
pub(super) fn field(raw: &[u8], key: &str) -> Option<Option<Value>> {
    let fields = stack_fields(raw)?;
    let Some(components) = fields.get("components") else {
        return Some(None);
    };
    let Value::Compound(components) = components else {
        return None;
    };
    let Some(custom) = components.get("minecraft:custom_data") else {
        return Some(None);
    };
    let Value::Compound(custom) = custom else {
        return None;
    };
    Some(custom.get(key).cloned())
}

pub(super) fn set_field(raw: &[u8], key: &str, value: Value) -> Stack {
    let mut fields = stack_fields(raw)?;
    let Value::Compound(components) = fields
        .entry("components".into())
        .or_insert_with(|| Value::Compound(HashMap::new()))
    else {
        return None;
    };
    components.remove("!minecraft:custom_data");
    let Value::Compound(custom) = components
        .entry("minecraft:custom_data".into())
        .or_insert_with(|| Value::Compound(HashMap::new()))
    else {
        return None;
    };
    custom.insert(key.into(), value);
    fastnbt::to_bytes(&fields).ok()
}

impl Tank {
    pub fn decode(raw: &[u8]) -> Option<Self> {
        if single_item_id(raw).as_deref() != Some(ID) {
            return None;
        }
        let state = match field(raw, KEY)? {
            None => Self::default(),
            Some(Value::ByteArray(bytes)) => {
                let bytes: Vec<_> = bytes.iter().map(|&v| v as u8).collect();
                serde_json::from_slice::<Self>(&bytes).ok()?
            }
            _ => return None,
        };
        ((state.amount == 0) == state.fluid.is_none()
            && state.components.len()
                <= moddedmc_api::services::carried_storage::MAX_FLUID_COMPONENTS
            && (state.components.is_empty()
                || state.fluid.as_deref().is_some_and(|id| id != xp::FLUID))
            && state.amount <= i32::MAX as u32
            && state.fluid.as_deref().is_none_or(|id| !id.is_empty())
            && (state.fluid.is_some() || state.components.is_empty())
            && state.components.len() <= moddedmc_api::abi::MAX_STACK_BYTES
            && state.slots.iter().flatten().all(|raw| {
                container_stack(raw).is_some()
                    || single_item_id(raw).is_some_and(|id| !id.starts_with("minecraft:"))
            }))
        .then_some(state)
    }

    pub fn encode(&self, raw: &[u8]) -> Stack {
        let bytes = serde_json::to_vec(self).ok()?;
        set_field(
            raw,
            KEY,
            Value::ByteArray(fastnbt::ByteArray::new(
                bytes.into_iter().map(|v| v as i8).collect(),
            )),
        )
    }

    pub fn resource(&self) -> Option<Fluid> {
        Some(Fluid {
            id: self.fluid.clone()?,
            components: self.components.clone(),
        })
    }

    fn matches(&self, fluid: &str, components: &[u8]) -> bool {
        self.fluid.as_deref() == Some(fluid) && self.components == components
    }

    pub fn insert(&mut self, fluid: &str, amount: u32, capacity: u32) -> u32 {
        self.insert_resource(fluid, &[], amount, capacity)
    }

    pub fn insert_resource(
        &mut self,
        fluid: &str,
        components: &[u8],
        amount: u32,
        capacity: u32,
    ) -> u32 {
        if fluid.is_empty() || (self.fluid.is_some() && !self.matches(fluid, components)) {
            return 0;
        }
        let moved = amount.min(capacity.saturating_sub(self.amount));
        if moved != 0 {
            if self.fluid.is_none() {
                self.fluid = Some(fluid.to_owned());
                self.components = components.to_vec();
            }
            self.amount += moved;
        }
        moved
    }

    pub fn extract(&mut self, fluid: &str, amount: u32) -> u32 {
        self.extract_resource(fluid, &[], amount)
    }

    pub fn extract_resource(&mut self, fluid: &str, components: &[u8], amount: u32) -> u32 {
        if !self.matches(fluid, components) {
            return 0;
        }
        let moved = self.amount.min(amount);
        self.amount -= moved;
        if self.amount == 0 {
            self.fluid = None;
            self.components.clear();
        }
        moved
    }

    /// Exchange one indivisible container against the tank. The clone ensures
    /// a failed fill/drain never changes either participant.
    fn exchange(&mut self, raw: &[u8], capacity: u32, fill: bool) -> Stack {
        if let Some(provider) = provider(raw) {
            let (fluid, amount) = if fill {
                (self.resource()?, self.amount)
            } else {
                let tank = provider.tanks(raw)?.into_iter().find(|tank| {
                    tank.fluid.as_ref().is_some_and(|fluid| {
                        self.fluid.is_none() || self.matches(&fluid.id, &fluid.components)
                    })
                })?;
                (
                    tank.fluid?,
                    tank.amount.min(capacity.saturating_sub(self.amount)),
                )
            };
            let (moved, replacement) = plan_item(provider, raw, &fluid, amount, fill)?;
            let accepted = if fill {
                self.extract_resource(&fluid.id, &fluid.components, moved)
            } else {
                self.insert_resource(&fluid.id, &fluid.components, moved, capacity)
            };
            return (accepted == moved).then_some(replacement);
        }
        let (container, count) = container_stack(raw)?;
        if count != 1 {
            return None;
        }
        let (fluid, amount, result) = if fill {
            let fluid = self.fluid.as_deref()?;
            let (result, amount) = container.filled_with(fluid)?;
            (fluid.to_owned(), amount, result)
        } else {
            let (fluid, amount, empty) = container.contents()?;
            (fluid.to_owned(), amount, empty)
        };
        let replacement = result.stack(1)?;
        if fill {
            if self.amount < amount || self.extract(&fluid, amount) != amount {
                return None;
            }
        } else if capacity.saturating_sub(self.amount) < amount
            || self.insert(&fluid, amount, capacity) != amount
        {
            return None;
        }
        Some(replacement)
    }

    pub(super) fn cursor_exchange(&mut self, raw: &[u8], capacity: u32) -> Stack {
        // The released handler attempts to fill the cursor before draining it.
        self.exchange(raw, capacity, true)
            .or_else(|| self.exchange(raw, capacity, false))
    }

    pub(super) fn accepts_change(&self, slot: usize, raw: &[u8], old: Option<&[u8]>) -> bool {
        let Some((kind, count)) = container_stack(raw) else {
            return provider(raw)
                .and_then(|provider| provider.tanks(raw))
                .is_some_and(|tanks| match slot {
                    0 => tanks.iter().any(|tank| {
                        tank.fluid.as_ref().is_some_and(|fluid| {
                            self.fluid.is_none() || self.matches(&fluid.id, &fluid.components)
                        })
                    }),
                    1 => tanks.iter().any(|tank| {
                        tank.amount < tank.capacity
                            && tank
                                .fluid
                                .as_ref()
                                .is_none_or(|fluid| self.matches(&fluid.id, &fluid.components))
                    }),
                    _ => false,
                });
        };
        if old
            .and_then(container_stack)
            .is_some_and(|(previous, n)| previous == kind && count <= n)
        {
            return true;
        }
        match slot {
            0 => kind
                .contents()
                .is_some_and(|(fluid, _, _)| self.fluid.is_none() || self.matches(fluid, &[])),
            // Core TankContainerHandler.java:66–79 accepts empty containers
            // regardless of the stored fluid; exchange still requires compatibility.
            1 => kind.contents().is_none(),
            _ => false,
        }
    }

    fn process_at(&mut self, capacity: u32, now: u64) -> bool {
        if self.last_transfer.is_some_and(|last| {
            now >= last && now - last < config().auto_fill_drain_container_cooldown
        }) || !self.process(capacity)
        {
            return false;
        }
        self.last_transfer = Some(now);
        true
    }

    pub fn process(&mut self, capacity: u32) -> bool {
        let before = self.clone();
        for input in 0..2 {
            let output = input + 2;
            let Some(raw) = self.slots[input].as_deref() else {
                continue;
            };
            let Some((container, count)) = container_stack(raw) else {
                if self.slots[output].is_none() && provider(raw).is_some() {
                    let mut trial = self.clone();
                    if let Some(result) = trial.exchange(raw, capacity, input == 1) {
                        trial.slots[input] = None;
                        trial.slots[output] = Some(result);
                        *self = trial;
                    }
                }
                continue;
            };
            // A single completed exchange can remain in its input when the
            // result slot is blocked. Recover it without exchanging fluid again.
            if container.contents().is_some() == (input == 1) {
                let existing = match self.slots[output].as_deref() {
                    None => 0,
                    Some(raw) => match container_stack(raw) {
                        Some((kind, count)) if kind == container => count,
                        _ => continue,
                    },
                };
                let moved = count.min(container.limit() - existing);
                if moved != 0 {
                    self.slots[output] = container.stack(existing + moved);
                    self.slots[input] = if moved == count {
                        None
                    } else {
                        container.stack(count - moved)
                    };
                }
                continue;
            }
            let mut next = self.clone();
            let Some(single) = container.stack(1) else {
                continue;
            };
            let Some(result) = next.exchange(&single, capacity, input == 1) else {
                continue;
            };
            let Some((result_kind, _)) = container_stack(&result) else {
                continue;
            };
            let existing = match next.slots[output].as_deref() {
                None => Some(0),
                Some(raw) => container_stack(raw)
                    .filter(|(kind, _)| *kind == result_kind)
                    .map(|(_, count)| count),
            };
            if let Some(existing) = existing.filter(|&n| n < result_kind.limit()) {
                next.slots[input] = if count == 1 {
                    None
                } else {
                    container.stack(count - 1)
                };
                next.slots[output] = result_kind.stack(existing + 1);
            } else if count == 1 {
                // The upstream transaction leaves the exchanged single item
                // in the input slot when the result slot cannot accept it.
                next.slots[input] = Some(result);
            } else {
                continue;
            }
            *self = next;
        }
        *self != before
    }
}

pub(super) fn provider(raw: &[u8]) -> Option<item_fluid::ItemFluid> {
    item_fluid::for_item(&single_item_id(raw)?)
}

pub(super) fn plan_item(
    provider: item_fluid::ItemFluid,
    raw: &[u8],
    fluid: &Fluid,
    amount: u32,
    insert: bool,
) -> Option<(u32, Vec<u8>)> {
    let (moved, after) = provider.plan(raw, fluid, amount, insert)?;
    single_item_id(&after)?;
    HOST.get()?.stacks.info(&after)?;
    Some((moved, after))
}

pub(super) fn filter_resource(raw: &[u8]) -> Option<Fluid> {
    if let Some(provider) = provider(raw) {
        return provider.tanks(raw)?.into_iter().find_map(|tank| tank.fluid);
    }
    let (id, _) = bucket_stack(raw)?;
    Some(Fluid {
        id: fluid_for_bucket(&id)?.to_owned(),
        components: Vec::new(),
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Container {
    Bucket,
    WaterBucket,
    LavaBucket,
    Bottle,
    WaterBottle,
    ExperienceBottle,
}

impl Container {
    fn id(self) -> &'static str {
        match self {
            Self::Bucket => "minecraft:bucket",
            Self::WaterBucket => "minecraft:water_bucket",
            Self::LavaBucket => "minecraft:lava_bucket",
            Self::Bottle => "minecraft:glass_bottle",
            Self::WaterBottle => "minecraft:potion",
            Self::ExperienceBottle => "minecraft:experience_bottle",
        }
    }

    fn limit(self) -> u32 {
        match self {
            Self::Bucket => 16,
            Self::Bottle | Self::ExperienceBottle => 64,
            _ => 1,
        }
    }

    fn contents(self) -> Option<(&'static str, u32, Self)> {
        match self {
            Self::WaterBucket => Some(("minecraft:water", BUCKET, Self::Bucket)),
            Self::LavaBucket => Some(("minecraft:lava", BUCKET, Self::Bucket)),
            Self::WaterBottle => Some(("minecraft:water", 250, Self::Bottle)),
            Self::ExperienceBottle => Some((xp::FLUID, 160, Self::Bottle)),
            _ => None,
        }
    }

    fn filled_with(self, fluid: &str) -> Option<(Self, u32)> {
        match (self, fluid) {
            (Self::Bucket, "minecraft:water") => Some((Self::WaterBucket, BUCKET)),
            (Self::Bucket, "minecraft:lava") => Some((Self::LavaBucket, BUCKET)),
            (Self::Bottle, "minecraft:water") => Some((Self::WaterBottle, 250)),
            (Self::Bottle, xp::FLUID) => Some((Self::ExperienceBottle, 160)),
            _ => None,
        }
    }

    fn stack(self, count: u32) -> Stack {
        let raw = bucket(self.id(), count)?;
        if self != Self::WaterBottle {
            return Some(raw);
        }
        let mut fields = stack_fields(&raw)?;
        fields.insert("components".into(), water_components());
        fastnbt::to_bytes(&fields).ok()
    }
}

fn water_components() -> Value {
    Value::Compound(HashMap::from([(
        "minecraft:potion_contents".into(),
        Value::Compound(HashMap::from([(
            "potion".into(),
            Value::String("minecraft:water".into()),
        )])),
    )]))
}

fn container_stack(raw: &[u8]) -> Option<(Container, u32)> {
    container_stack_with_match(raw, |a, b| {
        HOST.get()
            .and_then(|host| host.stacks.matches_components(a, b, true, true))
            == Some(true)
    })
}

fn container_stack_with_match(
    raw: &[u8],
    matches_components: impl Fn(&[u8], &[u8]) -> bool,
) -> Option<(Container, u32)> {
    let fields = stack_fields(raw)?;
    let Value::String(id) = fields.get("id")? else {
        return None;
    };
    let Value::Int(count) = fields.get("count")? else {
        return None;
    };
    let container = match id.as_str() {
        "minecraft:bucket" => Container::Bucket,
        "minecraft:water_bucket" => Container::WaterBucket,
        "minecraft:lava_bucket" => Container::LavaBucket,
        "minecraft:glass_bottle" => Container::Bottle,
        "minecraft:experience_bottle" => Container::ExperienceBottle,
        "minecraft:potion" => Container::WaterBottle,
        _ => return None,
    };
    let canonical = if container == Container::WaterBottle {
        fields.get("components") == Some(&water_components())
    } else {
        !fields
            .get("components")
            .is_some_and(|v| !matches!(v, Value::Compound(c) if c.is_empty()))
    };
    // Core TankContainerHandler.java:193–195 compares the effective components
    // of custom bottle containers, rather than their serialized patches.
    let supported = canonical
        || (matches!(
            container,
            Container::Bottle | Container::WaterBottle | Container::ExperienceBottle
        ) && matches_components(raw, &container.stack(1)?));
    if !supported {
        return None;
    }
    let count = u32::try_from(*count).ok()?;
    (1..=container.limit())
        .contains(&count)
        .then_some((container, count))
}

pub(super) fn fluid_for_bucket(id: &str) -> Option<&'static str> {
    match id {
        "minecraft:water_bucket" => Some("minecraft:water"),
        "minecraft:lava_bucket" => Some("minecraft:lava"),
        _ => None,
    }
}

pub(super) fn bucket_for_fluid(id: &str) -> Option<&'static str> {
    match id {
        "minecraft:water" => Some("minecraft:water_bucket"),
        "minecraft:lava" => Some("minecraft:lava_bucket"),
        _ => None,
    }
}

fn bucket_limit(id: &str) -> u32 {
    if id == "minecraft:bucket" { 16 } else { 1 }
}

pub(super) fn bucket_stack(raw: &[u8]) -> Option<(String, u32)> {
    let fields = stack_fields(raw)?;
    let Value::String(id) = fields.get("id")? else {
        return None;
    };
    let Value::Int(count) = fields.get("count")? else {
        return None;
    };
    // Do not silently discard a named or otherwise customized container.
    if fields
        .get("components")
        .is_some_and(|v| !matches!(v, Value::Compound(c) if c.is_empty()))
    {
        return None;
    }
    let count = u32::try_from(*count).ok()?;
    ((id == "minecraft:bucket" || fluid_for_bucket(id).is_some())
        && (1..=bucket_limit(id)).contains(&count))
    .then(|| (id.clone(), count))
}

pub(super) fn bucket(id: &str, count: u32) -> Stack {
    fastnbt::to_bytes(&HashMap::from([
        ("id", Value::String(id.into())),
        ("count", Value::Int(count as i32)),
    ]))
    .ok()
}

pub(super) fn accepts(slot: usize, raw: &[u8]) -> bool {
    container_stack(raw).is_some_and(|(kind, _)| match slot {
        0 | 3 => kind.contents().is_some(),
        1 | 2 => kind.contents().is_none(),
        _ => false,
    })
}

pub(super) fn fits(rows: u64, base: u32, amount: u32) -> bool {
    amount <= config().scaled(rows, base, config().capacity_per_slot_row)
}

pub(super) fn capacity(bag: &Bag, upgrades: &[Stack]) -> u32 {
    let columns = if bag.items.len() <= 81 { 9 } else { 12 };
    config().scaled(
        bag.items.len().div_ceil(columns) as u64,
        stack_effects::base_limit(upgrades),
        config().capacity_per_slot_row,
    )
}

pub(super) fn max_in_out(bag: &Bag) -> u32 {
    let columns = if bag.items.len() <= 81 { 9 } else { 12 };
    config()
        .scaled(
            bag.items.len().div_ceil(columns) as u64,
            stack_effects::base_limit(&bag.upgrades),
            config().max_input_output,
        )
        .max(BUCKET)
}

/// Move an arbitrary fluid ID through installed tanks in upgrade slot order.
/// Keep the original upgrades intact if any changed tank cannot be encoded.
pub(super) fn transfer_bag(bag: &mut Bag, fluid: &str, amount: u32, input: bool) -> Option<u32> {
    transfer_resource(bag, fluid, &[], amount, input)
}

pub(super) fn transfer_resource(
    bag: &mut Bag,
    fluid: &str,
    components: &[u8],
    amount: u32,
    input: bool,
) -> Option<u32> {
    if components.len() > moddedmc_api::services::carried_storage::MAX_FLUID_COMPONENTS
        || (fluid == xp::FLUID && !components.is_empty())
    {
        return None;
    }
    let cap = capacity(bag, &bag.upgrades);
    let limit = amount.min(max_in_out(bag));
    let mut remaining = limit;
    let mut upgrades = bag.upgrades.clone();
    let mut tanks: Vec<_> = upgrades
        .iter_mut()
        .flatten()
        .filter_map(|raw| Tank::decode(raw).map(|tank| (raw, tank)))
        .collect();
    if tanks.is_empty() {
        return Some(0);
    }
    let mode = input
        .then(|| fluid_void_mode(&bag.upgrades, fluid, components))
        .flatten();
    if mode == Some(filters::VoidMode::Always) {
        return Some(amount);
    }
    if mode == Some(filters::VoidMode::SlotOverflow) {
        // Prefer a tank containing the resource, even if that tank is full.
        // Otherwise use the first empty tank, and discard the remainder.
        let index = tanks
            .iter()
            .position(|(_, tank)| tank.matches(fluid, components))
            .or_else(|| tanks.iter().position(|(_, tank)| tank.fluid.is_none()));
        if let Some(index) = index {
            let (raw, tank) = &mut tanks[index];
            if tank.insert_resource(fluid, components, limit, cap) > 0 {
                **raw = tank.encode(raw)?;
            }
        }
        drop(tanks);
        bag.upgrades = upgrades;
        return Some(amount);
    }
    for (raw, mut tank) in tanks {
        if remaining == 0 {
            break;
        }
        let moved = if input {
            tank.insert_resource(fluid, components, remaining, cap)
        } else {
            tank.extract_resource(fluid, components, remaining)
        };
        if moved != 0 {
            *raw = tank.encode(raw)?;
            remaining -= moved;
        }
    }
    bag.upgrades = upgrades;
    Some(if mode == Some(filters::VoidMode::StorageOverflow) {
        amount
    } else {
        limit - remaining
    })
}

// Never infer an exclusion from a template whose provider is unavailable.
fn fluid_void_mode(
    upgrades: &[Stack],
    fluid: &str,
    components: &[u8],
) -> Option<filters::VoidMode> {
    use filters::{Kind, VoidMode};
    if components.is_empty() && bucket_for_fluid(fluid).is_none() {
        // A custom resource requires a provider-backed template.
        let known = upgrades
            .iter()
            .flatten()
            .filter_map(|raw| filters::Filter::read(raw))
            .any(|filter| {
                filter.void_fluids.iter().flatten().any(|f| f.id == fluid)
                    || filter
                        .templates
                        .iter()
                        .flatten()
                        .filter_map(|raw| filter_resource(raw))
                        .any(|resource| resource.id == fluid)
            });
        if !known {
            return None;
        }
    }
    let modes = upgrades.iter().flatten().filter_map(|raw| {
        if filters::kind(raw)?.0 != Kind::Void {
            return None;
        }
        let filter = filters::Filter::read(raw)?;
        if !filter.enabled {
            return None;
        }
        let mut matched = filter
            .void_fluids
            .iter()
            .flatten()
            .any(|resource| resource.id == fluid && resource.components == components);
        let mut unknown = false;
        for template in filter.templates.iter().flatten() {
            if let Some(resource) = filter_resource(template) {
                matched |= resource.id == fluid && resource.components == components;
            } else {
                unknown = true;
            }
        }
        (filter.allow == matched && (filter.allow || !unknown)).then_some(filter.void_mode)
    });
    // The handler tests Always before Slot Overflow and Storage Overflow.
    modes.min_by_key(|mode| match mode {
        VoidMode::Always => 0,
        VoidMode::SlotOverflow => 1,
        VoidMode::StorageOverflow => 2,
    })
}

pub(super) fn access() -> Vec<Access> {
    let mut access = vec![
        Access {
            take: false,
            insert: false
        };
        SLOTS
    ];
    for (slot, a) in access[..4].iter_mut().enumerate() {
        *a = Access {
            take: true,
            insert: slot < 2,
        };
    }
    access
}

pub(super) fn screen(state: &Tank, capacity: u32) -> Vec<Stack> {
    let mut stacks = vec![None; SLOTS];
    stacks[..4].clone_from_slice(&state.slots);
    stacks[45] = marker("minecraft:arrow");
    let label = format!(
        "{}: {} / {} mB",
        state.fluid.as_deref().unwrap_or("Empty"),
        state.amount,
        capacity
    );
    stacks[13] = processing::icon("minecraft:glass_bottle", &label);
    stacks
}

/// Process all tanks without requiring an open tank menu.
pub(super) fn process_bag(bag: &mut Bag, now: u64) -> bool {
    process_bag_except(bag, now, None)
}

pub(super) fn process_bag_except(bag: &mut Bag, now: u64, excluded: Option<usize>) -> bool {
    let cap = capacity(bag, &bag.upgrades);
    let mut changed = false;
    for (index, raw) in bag.upgrades.iter_mut().enumerate() {
        if excluded == Some(index) {
            continue;
        }
        let Some(raw) = raw else { continue };
        let Some(mut state) = Tank::decode(raw) else {
            continue;
        };
        if state.process_at(cap, now)
            && let Some(next) = state.encode(raw)
        {
            *raw = next;
            changed = true;
        }
    }
    changed
}

/// Run outside the menu click callback so the host can checkpoint both the
/// real player cursor and the saved backpack in a single transaction.
pub(super) fn exchange_cursor(
    world: World<'_>,
    entity: Entity<'_>,
    ctx: Context,
    expected: &[u8],
) -> bool {
    let Some(host) = HOST.get() else { return false };
    let Some(&kind) = KIND.get() else {
        return false;
    };
    let Some(&key) = super::KEY.get() else {
        return false;
    };
    let Some(player) = entity.as_player() else {
        return false;
    };
    let Some(slot) = index(ctx.page) else {
        return false;
    };
    if !ctx.owner.matches(entity)
        || !active(ctx)
        || !authorized_context(world, entity, ctx)
        || host.cursor.get(&player, kind, ctx.menu).as_deref() != Some(expected)
    {
        return false;
    }
    let committed = (|| {
        let _lock = STORE_LOCK.lock().ok()?;
        let before = host.transfers.read(world, key)??;
        let mut store = Store::decode(&before)?;
        if !active(ctx) || !store.live_context(world, ctx) {
            return None;
        }
        let snapshot = host.transfers.snapshot(entity)?;
        let (root, tier) = ctx.root();
        if !same_stack(&Some(snapshot.cursor.clone()), &Some(expected.to_vec())) {
            return None;
        }
        let cell = if let Some(session) = ctx.placed {
            if snapshot
                .slots
                .iter()
                .any(|raw| stack_bag(raw).is_some_and(|(id, _)| id == root))
            {
                return None;
            }
            let cell =
                placed_transfer::live_carrier_snapshot(world, &store, root, tier, session.position)
                    .filter(|cell| {
                        cell.state == session.state && cell.incarnation == session.incarnation
                    })?;
            let [x, y, z] = session.position;
            Some((moddedmc_api::Pos { x, y, z }, cell))
        } else {
            if !unique_carrier(snapshot.slots.iter().cloned(), root, tier) {
                return None;
            }
            None
        };
        let bag = store.recipe_bag_mut(ctx)?;
        let cap = capacity(bag, &bag.upgrades);
        let raw = bag.upgrades.get_mut(slot)?.as_mut()?;
        let mut state = Tank::decode(raw)?;
        let replacement = state.cursor_exchange(expected, cap)?;
        *raw = state.encode(raw)?;
        let bytes = serde_json::to_vec(&store).ok()?;
        let slots: Vec<_> = snapshot
            .slots
            .iter()
            .enumerate()
            .map(|(i, raw)| SlotEdit {
                slot: i as u32,
                expected: raw,
                replacement: raw,
            })
            .collect();
        let edit = player_transactions::ArchiveEdit {
            key,
            expected: Some(&before),
            replacement: &bytes,
            slots: &slots,
            selected: Some(snapshot.selected),
            selected_after: None,
            cursor: Some(player_transactions::StackEdit {
                expected: &snapshot.cursor,
                replacement: &replacement,
            }),
            item: None,
        };
        let committed = if let Some((position, cell)) = cell {
            player_transactions::require_archive_cell_transfers()
                .ok()?
                .compare(
                    world,
                    entity,
                    edit,
                    player_transactions::CellEdit {
                        position,
                        state: cell.state,
                        incarnation: cell.incarnation,
                        expected: Some(&cell.nbt),
                        replacement_state: cell.state,
                        replacement: Some(&cell.nbt),
                    },
                )
        } else {
            host.transfers.compare(world, entity, edit)
        };
        committed.then_some(())
    })();
    if committed.is_none() {
        return false;
    }
    // Reopen after the durable commit to refresh the gauge and native cursor.
    queue(
        world,
        ctx.owner,
        OpenRequest::From {
            context: ctx,
            destination: Destination::Page(ctx.page),
        },
    );
    true
}

pub(super) fn tick(world: World<'_>, now: u64) {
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
        let Some((before, mut state, cap)) = (|| {
            let _lock = STORE_LOCK.lock().ok()?;
            let store = read(world)?;
            if !active(ctx) || !store.live_context(world, ctx) {
                return None;
            }
            let bag = store.bags.get(&store.canonical(ctx.bag))?;
            let raw = bag.upgrades.get(slot)?.as_ref()?;
            Some((
                raw.clone(),
                Tank::decode(raw)?,
                capacity(bag, &bag.upgrades),
            ))
        })() else {
            continue;
        };
        if !state.process_at(cap, now) {
            continue;
        }
        let Some(after) = state.encode(&before) else {
            continue;
        };
        // Lock order is menu view -> store, matching managed clicks. Compare the
        // complete upgrade and capacity again under the persistence lock.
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
                if capacity(bag, &bag.upgrades) != cap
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

    #[test]
    fn tank_keeps_components_and_rejects_plain_or_different_resources() {
        let mut bag = Bag::new(0);
        bag.upgrades[0] = marker(ID);
        let fluid = "example:molten_metal";
        assert_eq!(
            transfer_resource(&mut bag, fluid, b"hot", 100, true),
            Some(100)
        );
        assert_eq!(transfer_bag(&mut bag, fluid, 100, false), Some(0));
        assert_eq!(
            transfer_resource(&mut bag, fluid, b"cold", 100, true),
            Some(0)
        );
        let state = Tank::decode(bag.upgrades[0].as_deref().unwrap()).unwrap();
        assert_eq!(state.components.as_slice(), b"hot");
        assert_eq!(
            transfer_resource(&mut bag, fluid, b"hot", 100, false),
            Some(100)
        );
        let empty = Tank::decode(bag.upgrades[0].as_deref().unwrap()).unwrap();
        assert!(empty.components.is_empty());
        assert!(empty.fluid.is_none());
    }

    #[test]
    fn fluid_void_modes_preserve_matching_tank_priority_and_ignore_opaque_resources() {
        use filters::VoidMode;
        let mut bag = Bag::new(3);
        let raw = marker(ID).unwrap();
        let cap = capacity(&bag, &bag.upgrades);
        let mut tank = Tank::default();
        assert_eq!(tank.insert("minecraft:water", cap - 200, cap), cap - 200);
        bag.upgrades[0] = Some(raw.clone());
        bag.upgrades[1] = tank.encode(&raw);
        let void_raw = marker("sophisticatedbackpacks:void_upgrade").unwrap();
        let mut filter = filters::Filter::read(&void_raw).unwrap();
        assert!(filter.set_template(0, bucket("minecraft:water_bucket", 1).as_deref()));
        let amount = |bag: &Bag, index: usize| {
            Tank::decode(bag.upgrades[index].as_deref().unwrap())
                .unwrap()
                .amount
        };
        for (mode, empty_amount, existing_amount) in [
            (VoidMode::Always, 0, cap - 200),
            (VoidMode::SlotOverflow, 0, cap),
            // Storage overflow fills every compatible tank in upgrade order.
            (VoidMode::StorageOverflow, 1000, cap - 200),
        ] {
            let mut trial = bag.clone();
            filter.void_mode = mode;
            trial.upgrades[2] = filter.write(&void_raw);
            assert_eq!(
                transfer_bag(&mut trial, "minecraft:water", 1000, true),
                Some(1000)
            );
            assert_eq!(amount(&trial, 0), empty_amount);
            assert_eq!(amount(&trial, 1), existing_amount);
        }
        filter.allow = false;
        filter.void_mode = VoidMode::Always;
        assert!(filter.set_template(1, marker("example:opaque_tank").as_deref()));
        bag.upgrades[2] = filter.write(&void_raw);
        assert_eq!(fluid_void_mode(&bag.upgrades, "minecraft:lava", &[]), None);
        assert_eq!(fluid_void_mode(&bag.upgrades, "example:oil", &[]), None);
        assert_eq!(
            transfer_bag(&mut bag, "minecraft:lava", 1000, true),
            Some(1000)
        );
        assert_eq!(amount(&bag, 0), 1000);
    }

    #[test]
    fn explicit_void_fluid_filters_preserve_component_identity_and_item_templates() {
        let raw = marker("sophisticatedbackpacks:void_upgrade").unwrap();
        let mut filter = filters::Filter::read(&raw).unwrap();
        assert!(filter.set_void_fluid(0, &bucket("minecraft:water_bucket", 1).unwrap()));
        assert!(filter.templates.iter().all(Option::is_none));
        filter.void_fluids[1] = Some(filters::VoidFluid {
            id: "example:oil".into(),
            components: b"warm".to_vec(),
        });
        let saved = filter.write(&raw).unwrap();
        assert_eq!(filters::Filter::read(&saved).unwrap(), filter);
        let upgrades = [Some(saved)];
        assert_eq!(
            fluid_void_mode(&upgrades, "minecraft:water", &[]),
            Some(filter.void_mode)
        );
        assert_eq!(
            fluid_void_mode(&upgrades, "example:oil", b"warm"),
            Some(filter.void_mode)
        );
        assert_eq!(fluid_void_mode(&upgrades, "example:oil", b"cold"), None);
        assert_eq!(fluid_void_mode(&upgrades, "example:oil", &[]), None);
        assert!(filter.set_void_fluid(0, &[]));
        assert!(filter.void_fluids[0].is_none());
        assert!(!filter.set_void_fluid(0, &marker("minecraft:stone").unwrap()));
    }

    #[test]
    fn component_variants_do_not_mix_or_convert_to_plain_fluid() {
        let raw = marker(ID).unwrap();
        let mut tank = Tank::default();
        assert_eq!(tank.insert_resource("test:oil", b"warm", 80, 100), 80);
        assert_eq!(tank.insert_resource("test:oil", b"cold", 20, 100), 0);
        assert_eq!(tank.extract("test:oil", 80), 0);
        let mut tank = Tank::decode(&tank.encode(&raw).unwrap()).unwrap();
        assert_eq!(tank.extract_resource("test:oil", b"warm", 100), 80);
        assert!(tank.components.is_empty());
        assert_eq!(tank.insert("test:oil", 50, 100), 50);
    }

    #[test]
    fn external_fluid_ids_persist_without_mixing_or_altering_container_slots() {
        let mut bag = Bag::new(0);
        let raw = marker(ID).unwrap();
        let mut tank = Tank::default();
        tank.slots[1] = bucket("minecraft:bucket", 1);
        tank.last_transfer = Some(17);
        bag.upgrades[0] = tank.encode(&raw);
        assert_eq!(
            transfer_bag(&mut bag, "example:oil", 1500, true),
            Some(1000)
        );
        assert_eq!(transfer_bag(&mut bag, "example:acid", 1000, true), Some(0));
        let mut saved = Tank::decode(bag.upgrades[0].as_deref().unwrap()).unwrap();
        assert_eq!(saved.fluid.as_deref(), Some("example:oil"));
        assert_eq!(saved.amount, 1000);
        assert_eq!(saved.slots, tank.slots);
        assert_eq!(saved.last_transfer, Some(17));
        assert!(
            saved
                .cursor_exchange(&bucket("minecraft:bucket", 1).unwrap(), 12000)
                .is_none()
        );
        assert_eq!(
            transfer_bag(&mut bag, "example:oil", 1000, false),
            Some(1000)
        );
        assert_eq!(
            Tank::decode(bag.upgrades[0].as_deref().unwrap()).unwrap(),
            tank
        );
    }

    #[test]
    fn bucket_exchange_is_exact_and_persists_with_upgrade() {
        let raw = marker(ID).unwrap();
        let mut tank = Tank::default();
        tank.slots[0] = bucket("minecraft:water_bucket", 1);
        assert!(tank.process(12_000));
        assert_eq!(tank.amount, 1000);
        assert!(same_stack(&tank.slots[2], &bucket("minecraft:bucket", 1)));
        assert!(tank.slots[0].is_none());
        let encoded = tank.encode(&raw).unwrap();
        let mut tank = Tank::decode(&encoded).unwrap();
        tank.slots[1] = bucket("minecraft:bucket", 2);
        assert!(tank.process(12_000));
        assert_eq!(tank.amount, 0);
        assert_eq!(tank.fluid, None);
        assert!(same_stack(&tank.slots[1], &bucket("minecraft:bucket", 1)));
        assert!(same_stack(
            &tank.slots[3],
            &bucket("minecraft:water_bucket", 1)
        ));
    }

    #[test]
    fn custom_bottles_match_effective_components() {
        let canonical = Container::Bottle.stack(1).unwrap();
        let mut fields = stack_fields(&canonical).unwrap();
        fields.insert(
            "components".into(),
            Value::Compound(HashMap::from([(
                "minecraft:max_stack_size".into(),
                Value::Int(64),
            )])),
        );
        let equivalent = fastnbt::to_bytes(&fields).unwrap();
        assert_eq!(
            container_stack_with_match(&equivalent, |a, b| {
                assert_eq!(stack_fields(a), Some(fields.clone()));
                assert_eq!(stack_fields(b), stack_fields(&canonical));
                true
            }),
            Some((Container::Bottle, 1))
        );
        assert_eq!(container_stack_with_match(&equivalent, |_, _| false), None);
        // A different item may not be accepted even if its components match.
        fields.insert("id".into(), Value::String("minecraft:stick".into()));
        let unrelated = fastnbt::to_bytes(&fields).unwrap();
        assert_eq!(container_stack_with_match(&unrelated, |_, _| true), None);
    }

    #[test]
    fn empty_bottles_can_wait_for_compatible_tank_fluid() {
        let mut tank = Tank::default();
        assert_eq!(tank.insert("minecraft:lava", 1000, 4000), 1000);
        let bottle = Container::Bottle.stack(1).unwrap();
        assert!(tank.accepts_change(1, &bottle, None));
        tank.slots[1] = Some(bottle);
        let before = tank.clone();
        assert!(!tank.process(4000));
        assert_eq!(tank, before);
        assert_eq!(tank.extract("minecraft:lava", 1000), 1000);
        assert_eq!(tank.insert("minecraft:water", 250, 4000), 250);
        assert!(tank.process(4000));
        assert_eq!(tank.amount, 0);
        assert!(tank.slots[1].is_none());
        assert_eq!(
            tank.slots[3].as_deref().and_then(container_stack),
            Some((Container::WaterBottle, 1))
        );
    }

    #[test]
    fn incompatible_partial_and_blocked_transfers_are_noops() {
        let mut tank = Tank::default();
        assert_eq!(tank.insert("minecraft:lava", 900, 1000), 900);
        tank.slots[0] = bucket("minecraft:water_bucket", 1);
        tank.slots[1] = bucket("minecraft:bucket", 1);
        let before = tank.clone();
        assert!(!tank.process(1000));
        assert_eq!(tank, before);
        tank.slots[0] = bucket("minecraft:lava_bucket", 1);
        let before = tank.clone();
        assert!(!tank.process(1000));
        assert_eq!(tank, before);
        tank.slots[2] = bucket("minecraft:bucket", 16);
        tank.slots[1] = None;
        let before = tank.clone();
        assert!(tank.process(2000));
        assert_eq!(tank.amount, before.amount + 1000);
        assert!(same_stack(&tank.slots[0], &bucket("minecraft:bucket", 1)));
        assert_eq!(tank.slots[2], before.slots[2]);
    }

    #[test]
    fn completed_containers_recover_after_result_slots_clear_without_fluid_exchange() {
        let raw = marker(ID).unwrap();
        let mut tank = Tank::default();
        tank.slots[0] = Container::WaterBucket.stack(1);
        tank.slots[2] = Container::Bucket.stack(16);
        tank.slots[1] = Container::Bottle.stack(1);
        tank.slots[3] = Container::ExperienceBottle.stack(1);
        assert!(tank.process(12_000));
        assert_eq!(tank.amount, 750);
        assert!(same_stack(&tank.slots[0], &Container::Bucket.stack(1)));
        assert!(same_stack(&tank.slots[1], &Container::WaterBottle.stack(1)));

        let mut tank = Tank::decode(&tank.encode(&raw).unwrap()).unwrap();
        let before = tank.clone();
        assert!(!tank.process(12_000));
        assert_eq!(tank, before);

        tank.slots[2] = Container::Bucket.stack(15);
        tank.slots[3] = None;
        assert!(tank.process(12_000));
        assert_eq!(tank.amount, 750);
        assert_eq!(tank.fluid.as_deref(), Some("minecraft:water"));
        assert!(tank.slots[0].is_none());
        assert!(tank.slots[1].is_none());
        assert!(same_stack(&tank.slots[2], &Container::Bucket.stack(16)));
        assert!(same_stack(&tank.slots[3], &Container::WaterBottle.stack(1)));
        assert!(!tank.process(12_000));
    }

    #[test]
    fn bottles_exchange_water_and_xp_without_mixing_or_partial_moves() {
        let mut tank = Tank::default();
        let xp = Container::ExperienceBottle.stack(1).unwrap();
        let empty = Container::Bottle.stack(1).unwrap();
        let water = Container::WaterBottle.stack(1).unwrap();
        assert!(tank.cursor_exchange(&xp, 159).is_none());
        assert_eq!(tank.amount, 0);
        assert!(same_stack(
            &tank.cursor_exchange(&xp, 1000),
            &Some(empty.clone())
        ));
        assert_eq!(tank.fluid.as_deref(), Some(xp::FLUID));
        assert_eq!(tank.amount, 160);
        assert!(tank.cursor_exchange(&water, 1000).is_none());
        assert!(same_stack(&tank.cursor_exchange(&empty, 1000), &Some(xp)));
        assert_eq!(tank.amount, 0);
        assert!(same_stack(
            &tank.cursor_exchange(&water, 1000),
            &Some(empty.clone())
        ));
        assert_eq!(tank.amount, 250);
        assert!(same_stack(
            &tank.cursor_exchange(&empty, 1000),
            &Some(water)
        ));
    }

    #[test]
    fn closed_processing_skips_the_open_tank_only() {
        let mut bag = Bag::new(3);
        let raw = marker(ID).unwrap();
        let mut tank = Tank::default();
        tank.slots[0] = Container::ExperienceBottle.stack(2);
        bag.upgrades[0] = tank.encode(&raw);
        bag.upgrades[1] = tank.encode(&raw);
        let before = bag.upgrades[0].clone();
        assert!(process_bag_except(&mut bag, 3, Some(0)));
        assert_eq!(bag.upgrades[0], before);
        assert_eq!(
            Tank::decode(bag.upgrades[1].as_deref().unwrap())
                .unwrap()
                .amount,
            160
        );
    }

    #[test]
    fn automatic_cooldown_and_stacked_result_backpressure() {
        let mut tank = Tank::default();
        tank.slots[0] = Container::ExperienceBottle.stack(2);
        assert!(tank.process_at(1000, 3));
        assert!(!tank.process_at(1000, 22));
        assert!(tank.process_at(1000, 23));
        assert_eq!(tank.amount, 320);
        tank.slots[0] = Container::ExperienceBottle.stack(2);
        tank.slots[2] = Container::Bottle.stack(64);
        let before = tank.clone();
        assert!(!tank.process_at(1000, 43));
        assert_eq!(tank, before);
    }

    #[test]
    fn config_scales_capacity_and_transfer_independently() {
        let config = Config {
            capacity_per_slot_row: 2000,
            stack_multiplier_ratio: 0.5,
            max_input_output: 100,
            ..Config::default()
        };
        assert!(config.valid());
        assert_eq!(config.scaled(3, 128, config.capacity_per_slot_row), 9000);
        assert_eq!(config.scaled(3, 128, config.max_input_output), 450);
        assert_eq!(config.scaled(10, u32::MAX, 20000), i32::MAX as u32);
    }

    #[test]
    fn omega_tank_scaling_matches_java_float_multiplier() {
        let config = Config {
            stack_multiplier_ratio: 0.0001,
            max_input_output: 1000,
            ..Config::default()
        };
        let base =
            stack_effects::base_limit(&[marker("sophisticatedbackpacks:stack_upgrade_omega_tier")]);
        assert_eq!(
            config.scaled(10, base, config.capacity_per_slot_row),
            134_257_724
        );
        assert_eq!(config.scaled(10, base, config.max_input_output), 33_564_431);
    }

    #[test]
    fn capacity_matches_rows_and_multiplier() {
        let mut bag = Bag::new(5);
        assert_eq!(capacity(&bag, &bag.upgrades), 40_000);
        bag.upgrades[0] = marker("sophisticatedbackpacks:stack_upgrade_starter_tier");
        assert_eq!(capacity(&bag, &bag.upgrades), 60_000);
    }

    #[test]
    fn tank_pages_do_not_overlap_processing_or_jukebox() {
        for page in FIRST_PAGE..FIRST_PAGE + MAX_UPGRADES {
            assert!(!processing::is_choice_page(page));
            assert!(jukebox_slot(page).is_none());
            assert!(!(FILTER_PAGE..FILTER_PAGE + MAX_UPGRADES).contains(&page));
            assert!(!(MEMORY_PAGE..NOSORT_PAGE + UPGRADES).contains(&page));
        }
    }
}
