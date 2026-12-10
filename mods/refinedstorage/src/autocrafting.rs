//! The Autocrafter: nine crafting patterns resolved against their live recipe,
//! and the v3.2.1 autocrafting tasks whose root pattern it provides.

use crate::{
    craft::Pattern,
    processing::ProcessingPattern,
    special::{SmithingPattern, StonecutterPattern},
    stack::Stack,
    storage_policy::Redstone,
    task::{
        External, Ingredient, Layout, List, Progress, SinkDetails, SinkResult, Task, TaskPattern,
        TaskState,
    },
};
use fastnbt::{ByteArray, Value};
use moddedmc_api::{
    Pos,
    content::{EntitySnapshot, World},
    crafting::RecipeMatch,
};
use std::{
    collections::HashMap,
    sync::{
        LazyLock,
        atomic::{AtomicU64, Ordering},
    },
    time::{SystemTime, UNIX_EPOCH},
};

type Compound = HashMap<String, Value>;
const KEY: &str = "refinedstorage_autocrafting";
const VERSION: i32 = 2;
pub(crate) const MAX_PATTERNS: usize = 9;
const MAX_TASKS: usize = 32;
const MAX_ENTRIES: usize = 1024;
/// `UpgradeDestinations.AUTOCRAFTER` takes four speed upgrades.
pub const MAX_SPEED_UPGRADES: u8 = 4;
const SPEED_UPGRADE: &str = "refinedstorage:speed_upgrade";
const PROCESSING: &str = "processing";
const STONECUTTER: &str = "stonecutter";
const SMITHING_TABLE: &str = "smithingTable";

/// A Pattern item holding this mod data.
fn pattern_item(data: &[u8]) -> Option<Vec<u8>> {
    let raw = Compound::from([
        ("id".into(), Value::String("refinedstorage:pattern".into())),
        ("count".into(), Value::Int(1)),
        (
            "components".into(),
            Value::Compound(Compound::from([(
                "minecraft:custom_data".into(),
                Value::Compound(Compound::from([(
                    "moddedmc:data".into(),
                    Value::ByteArray(ByteArray::new(
                        data.iter().copied().map(|value| value as i8).collect(),
                    )),
                )])),
            )])),
        ),
    ]);
    fastnbt::to_bytes(&raw).ok()
}

#[derive(Clone, Debug)]
pub struct RecipePattern {
    pub grid: Pattern,
    pub result: Stack,
    pub id: Option<String>,
    pub serializer: String,
}

impl RecipePattern {
    pub fn from_live(grid: Pattern, recipe: &RecipeMatch) -> Option<Self> {
        if grid.slots.iter().all(Option::is_none) {
            return None;
        }
        let mut grid = grid;
        if !grid.remember_recipe(recipe) {
            return None;
        }
        let result = Stack::parse(&recipe.result)?;
        if recipe.serializer.is_empty()
            || recipe.serializer.len() > 256
            || recipe
                .id
                .as_ref()
                .is_some_and(|id| id.is_empty() || id.len() > 256)
        {
            return None;
        }
        Some(Self {
            grid,
            result,
            id: recipe.id.clone(),
            serializer: recipe.serializer.clone(),
        })
    }

    pub fn matches(&self, live: &RecipeMatch) -> bool {
        let Some(result) = Stack::parse(&live.result) else {
            return false;
        };
        self.result.same_item(&result)
            && self.result.count == result.count
            && self.id == live.id
            && self.serializer == live.serializer
    }

    fn fields(&self) -> Option<Compound> {
        let mut grid = Compound::new();
        self.grid.encode(&mut grid)?;
        let mut result = self.result.key.clone();
        result.insert(
            "count".into(),
            Value::Int(i32::try_from(self.result.count).ok()?),
        );
        let mut fields = Compound::from([
            ("version".into(), Value::Int(1)),
            ("grid".into(), Value::Compound(grid)),
            ("result".into(), Value::Compound(result)),
            ("serializer".into(), Value::String(self.serializer.clone())),
        ]);
        if let Some(id) = &self.id {
            fields.insert("id".into(), Value::String(id.clone()));
        }
        Some(fields)
    }

    fn decode(fields: &Compound) -> Option<Self> {
        if fields.get("version") != Some(&Value::Int(1)) {
            return None;
        }
        let (
            Some(Value::Compound(grid)),
            Some(Value::Compound(result)),
            Some(Value::String(serializer)),
        ) = (
            fields.get("grid"),
            fields.get("result"),
            fields.get("serializer"),
        )
        else {
            return None;
        };
        let id = match fields.get("id") {
            None => None,
            Some(Value::String(id)) if !id.is_empty() && id.len() <= 256 => Some(id.clone()),
            _ => return None,
        };
        let recipe = RecipeMatch {
            result: fastnbt::to_bytes(result).ok()?,
            id,
            serializer: serializer.clone(),
        };
        Self::from_live(Pattern::decode(grid)?, &recipe)
    }

    /// This is stored in the Pattern item's mod data, not an arbitrary
    /// unrestricted NBT payload. Every load revalidates bounds and structure.
    pub fn item_data(&self) -> Option<Vec<u8>> {
        let data = fastnbt::to_bytes(&self.fields()?).ok()?;
        (data.len() <= moddedmc_api::interaction::MAX_STACK_DATA).then_some(data)
    }
    pub fn from_item_data(bytes: &[u8]) -> Option<Self> {
        if bytes.len() > moddedmc_api::interaction::MAX_STACK_DATA {
            return None;
        }
        let fields: Compound = fastnbt::from_bytes(bytes).ok()?;
        Self::decode(&fields)
    }

    pub fn item_stack(&self) -> Option<Vec<u8>> {
        pattern_item(&self.item_data()?)
    }

    pub fn same_recipe(&self, other: &Self) -> bool {
        self.id == other.id
            && self.serializer == other.serializer
            && self.grid.fuzzy == other.grid.fuzzy
            && self.result.same_item(&other.result)
            && self.result.count == other.result.count
            && self
                .grid
                .slots
                .iter()
                .zip(other.grid.slots.iter())
                .all(|(left, right)| match (left, right) {
                    (None, None) => true,
                    (Some(a), Some(b)) => a.same_item(b) && a.count == b.count,
                    _ => false,
                })
    }
}

/// A pattern installed in an Autocrafter.
#[derive(Clone, Debug)]
#[expect(
    clippy::large_enum_variant,
    reason = "at most nine per Autocrafter, moved rarely"
)]
pub enum Installed {
    Crafting(RecipePattern),
    Processing(ProcessingPattern),
    Stonecutter(StonecutterPattern),
    SmithingTable(SmithingPattern),
}

impl Installed {
    pub fn from_item_data(data: &[u8]) -> Option<Self> {
        if data.len() > moddedmc_api::interaction::MAX_STACK_DATA {
            return None;
        }
        if let Ok(fields) = fastnbt::from_bytes::<Compound>(data)
            && (fields.contains_key(STONECUTTER) || fields.contains_key(SMITHING_TABLE))
        {
            return Self::decode(&fields);
        }
        RecipePattern::from_item_data(data)
            .map(Self::Crafting)
            .or_else(|| ProcessingPattern::from_item_data(data).map(Self::Processing))
    }
    /// The Pattern item's mod data.
    pub fn item_data(&self) -> Option<Vec<u8>> {
        match self {
            Self::Crafting(pattern) => pattern.item_data(),
            Self::Processing(pattern) => pattern.item_data(),
            Self::Stonecutter(_) | Self::SmithingTable(_) => {
                let data = fastnbt::to_bytes(&self.fields()?).ok()?;
                (data.len() <= moddedmc_api::interaction::MAX_STACK_DATA).then_some(data)
            }
        }
    }
    /// The output shown and requested for this pattern: a processing
    /// pattern's first output.
    pub fn result(&self) -> Option<&Stack> {
        match self {
            Self::Crafting(pattern) => Some(&pattern.result),
            Self::Processing(pattern) => pattern.outputs.iter().flatten().next(),
            Self::Stonecutter(pattern) => Some(&pattern.output),
            Self::SmithingTable(pattern) => Some(&pattern.result),
        }
    }
    pub fn item_stack(&self) -> Option<Vec<u8>> {
        match self {
            Self::Crafting(pattern) => pattern.item_stack(),
            Self::Processing(pattern) => pattern.item_stack(),
            Self::Stonecutter(_) | Self::SmithingTable(_) => pattern_item(&self.item_data()?),
        }
    }
    pub fn same(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Crafting(a), Self::Crafting(b)) => a.same_recipe(b),
            (Self::Processing(a), Self::Processing(b)) => a.same_pattern(b),
            (Self::Stonecutter(a), Self::Stonecutter(b)) => a.same(b),
            (Self::SmithingTable(a), Self::SmithingTable(b)) => a.same(b),
            _ => false,
        }
    }
    fn fields(&self) -> Option<Compound> {
        match self {
            Self::Crafting(pattern) => pattern.fields(),
            Self::Stonecutter(pattern) => Some(Compound::from([(
                STONECUTTER.into(),
                Value::Compound(pattern.fields()?),
            )])),
            Self::SmithingTable(pattern) => Some(Compound::from([(
                SMITHING_TABLE.into(),
                Value::Compound(pattern.fields()?),
            )])),
            Self::Processing(pattern) => Some(Compound::from([(
                PROCESSING.into(),
                Value::ByteArray(ByteArray::new(
                    pattern
                        .item_data()?
                        .iter()
                        .map(|&byte| byte as i8)
                        .collect(),
                )),
            )])),
        }
    }
    fn decode(fields: &Compound) -> Option<Self> {
        match (fields.get(STONECUTTER), fields.get(SMITHING_TABLE)) {
            (Some(Value::Compound(state)), None) => {
                return StonecutterPattern::decode(state).map(Self::Stonecutter);
            }
            (None, Some(Value::Compound(state))) => {
                return SmithingPattern::decode(state).map(Self::SmithingTable);
            }
            (None, None) => {}
            _ => return None,
        }
        match fields.get(PROCESSING) {
            Some(Value::ByteArray(data)) => ProcessingPattern::from_item_data(
                &data.iter().map(|&byte| byte as u8).collect::<Vec<_>>(),
            )
            .map(Self::Processing),
            Some(_) => None,
            None => RecipePattern::decode(fields).map(Self::Crafting),
        }
    }
}

/// An item resource: equal by id and components, never by count.
#[derive(Clone, Debug)]
pub struct Item(pub Stack);

impl PartialEq for Item {
    fn eq(&self, other: &Self) -> bool {
        self.0.same_item(&other.0)
    }
}

impl Item {
    fn encode(&self) -> Value {
        Value::Compound(self.0.key.clone())
    }
    fn decode(value: &Value) -> Option<Self> {
        let Value::Compound(key) = value else {
            return None;
        };
        let mut nbt = key.clone();
        nbt.insert("count".into(), Value::Int(1));
        Stack::parse(&fastnbt::to_bytes(&nbt).ok()?).map(Self)
    }
}

/// `LockMode`: when an Autocrafter refuses further iterations of external
/// patterns. The position in `ALL` is the `LockModeSettings` id it saves.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LockMode {
    #[default]
    Never,
    UntilRedstonePulseReceived,
    UntilConnectedMachineIsEmpty,
    UntilAllOutputsAreReceived,
    UntilHighRedstoneSignal,
    UntilLowRedstoneSignal,
}

impl LockMode {
    pub const ALL: [Self; 6] = [
        Self::Never,
        Self::UntilRedstonePulseReceived,
        Self::UntilConnectedMachineIsEmpty,
        Self::UntilAllOutputsAreReceived,
        Self::UntilHighRedstoneSignal,
        Self::UntilLowRedstoneSignal,
    ];
    fn id(self) -> usize {
        Self::ALL.iter().position(|mode| *mode == self).unwrap_or(0)
    }
    /// Unknown ids read as `Never`, as `LockModeSettings.getLockMode` does.
    fn from_id(id: i32) -> Self {
        usize::try_from(id)
            .ok()
            .and_then(|id| Self::ALL.get(id))
            .copied()
            .unwrap_or_default()
    }
    pub fn toggle(self) -> Self {
        Self::ALL[(self.id() + 1) % Self::ALL.len()]
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::Never => "Never",
            Self::UntilRedstonePulseReceived => "Lock until redstone pulse is received",
            Self::UntilConnectedMachineIsEmpty => "Lock until connected machine is empty",
            Self::UntilAllOutputsAreReceived => "Lock until all outputs are received",
            Self::UntilHighRedstoneSignal => "Lock until high redstone signal",
            Self::UntilLowRedstoneSignal => "Lock until low redstone signal",
        }
    }
}

pub fn from_nbt(nbt: &[u8]) -> Option<Autocrafter> {
    Autocrafter::decode(&fastnbt::from_bytes(nbt).ok()?)
}

/// The Autocrafter's installed patterns and the tasks it owns, saved with it
/// like the source's `tasks` tag.
#[derive(Clone, Debug, Default)]
pub struct Autocrafter {
    pub patterns: Vec<Installed>,
    pub(crate) pattern_slots: Vec<u8>,
    pub(crate) hidden_from_manager: bool,
    pub tasks: Vec<Task<Item>>,
    pub redstone: Redstone,
    pub lock_mode: LockMode,
    pub locked: bool,
    pub was_powered: bool,
    pub upgrades: Vec<Stack>,
}

impl Autocrafter {
    pub fn speed_upgrades(&self) -> u8 {
        self.upgrades.len() as u8
    }

    pub fn install_upgrade(&mut self, item: &Stack) -> bool {
        if item.id != SPEED_UPGRADE || self.speed_upgrades() >= MAX_SPEED_UPGRADES {
            return false;
        }
        let Some(item) = item.with_count(1).and_then(|raw| Stack::parse(&raw)) else {
            return false;
        };
        self.upgrades.push(item);
        true
    }

    /// `getTickRate`: ticks between steps of this Autocrafter's patterns.
    pub fn tick_rate(&self) -> u64 {
        match self.speed_upgrades() {
            0 => 10,
            1 => 8,
            2 => 6,
            3 => 4,
            _ => 2,
        }
    }
    /// `getSteps`: how many times a pattern steps when it may.
    pub fn steps(&self) -> u32 {
        u32::from(self.speed_upgrades().min(MAX_SPEED_UPGRADES)) + 1
    }
    pub fn enabled(&self, powered: bool) -> bool {
        self.redstone.active(powered)
    }
    /// `setLockMode`.
    pub fn set_lock_mode(&mut self, mode: LockMode) {
        self.lock_mode = mode;
        self.locked = false;
        self.was_powered = false;
    }
    /// `updateLocked`, every tick. `machine_empty` is `None` without a sink.
    /// True when the saved lock state changed.
    pub fn update_locked(
        &mut self,
        powered: bool,
        machine_empty: impl FnOnce() -> Option<bool>,
    ) -> bool {
        let before = (self.locked, self.was_powered);
        self.locked = match self.lock_mode {
            LockMode::Never => false,
            // `isLockedInPulseMode`: unlocks on the falling edge.
            LockMode::UntilRedstonePulseReceived => {
                if powered {
                    self.was_powered = true;
                    self.locked
                } else if self.was_powered {
                    self.was_powered = false;
                    false
                } else {
                    self.locked
                }
            }
            LockMode::UntilConnectedMachineIsEmpty => machine_empty() == Some(false),
            LockMode::UntilAllOutputsAreReceived => self.locked,
            LockMode::UntilHighRedstoneSignal => !powered,
            LockMode::UntilLowRedstoneSignal => powered,
        };
        before != (self.locked, self.was_powered)
    }
    /// `updateLockedAfterAccept`, after a real insert into the sink was accepted.
    pub fn accepted(&mut self, machine_empty: impl FnOnce() -> Option<bool>) -> bool {
        let before = self.locked;
        match self.lock_mode {
            LockMode::UntilConnectedMachineIsEmpty => {
                self.locked = machine_empty() == Some(false);
            }
            LockMode::UntilRedstonePulseReceived | LockMode::UntilAllOutputsAreReceived => {
                self.locked = true;
            }
            _ => {}
        }
        before != self.locked
    }
    /// `receivedExternalIteration`.
    pub fn received(&mut self) -> bool {
        let unlock = self.lock_mode == LockMode::UntilAllOutputsAreReceived && self.locked;
        if unlock {
            self.locked = false;
        }
        unlock
    }
    /// Same patterns and settings, ignoring tasks and lock state, which change
    /// as tasks run. Patterns compare decoded: their saved bytes are not stable.
    pub fn same_settings(&self, other: &Self) -> bool {
        self.redstone == other.redstone
            && self.lock_mode == other.lock_mode
            && self.upgrades.len() == other.upgrades.len()
            && self
                .upgrades
                .iter()
                .zip(&other.upgrades)
                .all(|(a, b)| a.same_item(b))
            && self.hidden_from_manager == other.hidden_from_manager
            && self.pattern_slots == other.pattern_slots
            && self.patterns.len() == other.patterns.len()
            && self
                .patterns
                .iter()
                .zip(&other.patterns)
                .all(|(a, b)| a.same(b))
    }
    pub fn install(&mut self, pattern: Installed) -> bool {
        if self.patterns.len() >= MAX_PATTERNS
            || self.patterns.iter().any(|saved| saved.same(&pattern))
        {
            return false;
        }
        let Some(slot) = (0..MAX_PATTERNS as u8).find(|slot| !self.pattern_slots.contains(slot))
        else {
            return false;
        };
        let index = self.pattern_slots.partition_point(|&other| other < slot);
        self.pattern_slots.insert(index, slot);
        self.patterns.insert(index, pattern);
        true
    }
    /// Running tasks keep their own copy of each layout, so a pattern can
    /// always be taken out.
    pub fn eject(&mut self, index: usize) -> Option<Installed> {
        if index >= self.patterns.len() {
            return None;
        }
        self.pattern_slots.remove(index);
        Some(self.patterns.remove(index))
    }

    pub(crate) fn replace_patterns(
        &mut self,
        slots: [Option<Installed>; MAX_PATTERNS],
    ) -> Option<()> {
        let mut found: Vec<Installed> = Vec::new();
        let mut indexes = Vec::new();
        for (slot, pattern) in slots.into_iter().enumerate() {
            let Some(pattern) = pattern else {
                continue;
            };
            if found.iter().any(|other| other.same(&pattern)) {
                return None;
            }
            found.push(pattern);
            indexes.push(slot as u8);
        }
        self.patterns = found;
        self.pattern_slots = indexes;
        Some(())
    }

    pub fn add_task(&mut self, task: Task<Item>) -> bool {
        if self.tasks.len() >= MAX_TASKS {
            return false;
        }
        self.tasks.push(task);
        true
    }
    pub fn tasks_for(&self, resource: &Stack) -> usize {
        self.tasks
            .iter()
            .filter(|task| task.resource == Item(resource.clone()))
            .count()
    }
    /// Cancels the newest task for a resource; it returns its internal storage.
    pub fn cancel_newest(&mut self, resource: &Stack) -> bool {
        let Some(task) = self
            .tasks
            .iter_mut()
            .rev()
            .find(|task| !task.cancelled && task.resource == Item(resource.clone()))
        else {
            return false;
        };
        task.cancel();
        true
    }
    pub fn decode(root: &Compound) -> Option<Self> {
        let Some(saved) = root.get(KEY) else {
            return Some(Self::default());
        };
        let Value::Compound(saved) = saved else {
            return None;
        };
        let redstone = match saved.get("needsSignal") {
            None => Redstone::Ignore,
            Some(Value::Byte(enabled)) => Redstone::from_id(*enabled)?,
            _ => return None,
        };
        let (patterns, tasks) = match (saved.get("version"), saved.get("patterns")) {
            // Version 1 queued plain repeat counts; those requests are not tasks.
            (Some(Value::Int(1)), _) => {
                let Some(Value::List(jobs)) = saved.get("jobs") else {
                    return None;
                };
                let mut patterns = Vec::with_capacity(jobs.len());
                for job in jobs {
                    let Value::Compound(fields) = job else {
                        return None;
                    };
                    let Some(Value::Compound(pattern)) = fields.get("pattern") else {
                        return None;
                    };
                    patterns.push(Installed::Crafting(RecipePattern::decode(pattern)?));
                }
                (patterns, Vec::new())
            }
            (Some(Value::Int(VERSION)), Some(Value::List(entries))) => {
                let mut patterns = Vec::with_capacity(entries.len());
                for entry in entries {
                    let Value::Compound(pattern) = entry else {
                        return None;
                    };
                    patterns.push(Installed::decode(pattern)?);
                }
                let Some(Value::List(saved_tasks)) = saved.get("tasks") else {
                    return None;
                };
                if saved_tasks.len() > MAX_TASKS {
                    return None;
                }
                let tasks = saved_tasks
                    .iter()
                    .map(decode_task)
                    .collect::<Option<Vec<_>>>()?;
                (patterns, tasks)
            }
            _ => return None,
        };
        let flag = |key| match saved.get(key) {
            None => Some(false),
            Some(Value::Byte(value)) => Some(*value != 0),
            _ => None,
        };
        let lock_mode = match saved.get("lm") {
            None => LockMode::Never,
            Some(Value::Int(id)) => LockMode::from_id(*id),
            _ => return None,
        };
        let legacy_count = match saved.get("speedUpgrades") {
            None => None,
            Some(Value::Byte(count)) => u8::try_from(*count)
                .ok()
                .filter(|count| *count <= MAX_SPEED_UPGRADES)
                .map(Some)?,
            _ => return None,
        };
        let upgrades = match saved.get("upgrades") {
            None => (0..legacy_count.unwrap_or(0))
                .map(|_| Stack::of(SPEED_UPGRADE))
                .collect::<Option<Vec<_>>>()?,
            Some(Value::List(items)) if items.len() <= usize::from(MAX_SPEED_UPGRADES) => {
                let upgrades = items
                    .iter()
                    .map(crate::upgrade::decode_installed)
                    .collect::<Option<Vec<_>>>()?;
                if upgrades.iter().any(|item| item.id != SPEED_UPGRADE)
                    || legacy_count.is_some_and(|count| usize::from(count) != upgrades.len())
                {
                    return None;
                }
                upgrades
            }
            _ => return None,
        };
        let mut state = Self {
            patterns: Vec::new(),
            pattern_slots: Vec::new(),
            hidden_from_manager: matches!(saved.get("vaum"), Some(Value::Byte(0))),
            tasks,
            redstone,
            lock_mode,
            locked: flag("locked")?,
            was_powered: flag("wp")?,
            upgrades,
        };
        if patterns.len() > MAX_PATTERNS || !patterns.into_iter().all(|p| state.install(p)) {
            return None;
        }
        if let Some(value) = saved.get("patternSlots") {
            let Value::ByteArray(slots) = value else {
                return None;
            };
            let slots: Vec<_> = slots.iter().copied().map(i8::cast_unsigned).collect();
            if slots.len() != state.patterns.len()
                || slots.iter().any(|&slot| usize::from(slot) >= MAX_PATTERNS)
                || slots.windows(2).any(|pair| pair[0] >= pair[1])
            {
                return None;
            }
            state.pattern_slots = slots;
        }
        Some(state)
    }
    pub fn encode(&self, root: &mut Compound) -> Option<()> {
        if self.patterns.len() > MAX_PATTERNS
            || self.tasks.len() > MAX_TASKS
            || self.upgrades.len() > usize::from(MAX_SPEED_UPGRADES)
            || self
                .upgrades
                .iter()
                .any(|item| item.id != SPEED_UPGRADE || item.count != 1)
        {
            return None;
        }
        let patterns = self
            .patterns
            .iter()
            .map(|pattern| pattern.fields().map(Value::Compound))
            .collect::<Option<Vec<_>>>()?;
        let tasks = self
            .tasks
            .iter()
            .map(encode_task)
            .collect::<Option<Vec<_>>>()?;
        root.insert(
            KEY.into(),
            Value::Compound(Compound::from([
                ("version".into(), Value::Int(VERSION)),
                ("needsSignal".into(), Value::Byte(self.redstone.id())),
                ("patterns".into(), Value::List(patterns)),
                (
                    "patternSlots".into(),
                    Value::ByteArray(ByteArray::new(
                        self.pattern_slots
                            .iter()
                            .copied()
                            .map(u8::cast_signed)
                            .collect(),
                    )),
                ),
                (
                    "vaum".into(),
                    Value::Byte(i8::from(!self.hidden_from_manager)),
                ),
                ("tasks".into(), Value::List(tasks)),
                ("lm".into(), Value::Int(self.lock_mode.id() as i32)),
                ("locked".into(), Value::Byte(i8::from(self.locked))),
                ("wp".into(), Value::Byte(i8::from(self.was_powered))),
                (
                    "speedUpgrades".into(),
                    Value::Byte(i8::try_from(self.speed_upgrades()).ok()?),
                ),
                (
                    "upgrades".into(),
                    Value::List(
                        self.upgrades
                            .iter()
                            .map(crate::upgrade::encode_installed)
                            .collect(),
                    ),
                ),
            ])),
        );
        Some(())
    }
}

pub fn now_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|elapsed| u64::try_from(elapsed.as_millis()).ok())
        .unwrap_or(0)
}

/// A fresh `TaskId`, unique across the server's tasks and saved as a Long.
pub fn new_task_id() -> u64 {
    static NEXT: LazyLock<AtomicU64> =
        LazyLock::new(|| AtomicU64::new(now_millis().wrapping_mul(1_000_003)));
    NEXT.fetch_add(1, Ordering::Relaxed) & i64::MAX.unsigned_abs()
}

fn long(value: u64) -> Option<Value> {
    i64::try_from(value).ok().map(Value::Long)
}
fn get_long(fields: &Compound, key: &str) -> Option<u64> {
    match fields.get(key)? {
        Value::Long(value) => u64::try_from(*value).ok(),
        _ => None,
    }
}
fn get_flag(fields: &Compound, key: &str) -> Option<bool> {
    match fields.get(key)? {
        Value::Byte(flag) => Some(*flag != 0),
        _ => None,
    }
}
fn compound(value: &Value) -> Option<&Compound> {
    match value {
        Value::Compound(fields) => Some(fields),
        _ => None,
    }
}
fn entries<'a>(fields: &'a Compound, key: &str) -> Option<&'a [Value]> {
    match fields.get(key)? {
        Value::List(values) if values.len() <= MAX_ENTRIES => Some(values),
        _ => None,
    }
}

fn encode_list(list: &List<Item>) -> Option<Value> {
    list.entries()
        .iter()
        .map(|(item, amount)| {
            Some(Value::Compound(Compound::from([
                ("item".into(), item.encode()),
                ("amount".into(), long(*amount)?),
            ])))
        })
        .collect::<Option<Vec<_>>>()
        .map(Value::List)
}
fn decode_list(fields: &Compound, key: &str) -> Option<List<Item>> {
    entries(fields, key)?
        .iter()
        .map(|entry| {
            let entry = compound(entry)?;
            // Spent ingredient choices stay at zero, as in the source map.
            let amount = get_long(entry, "amount")?;
            Some((Item::decode(entry.get("item")?)?, amount))
        })
        .collect::<Option<Vec<_>>>()
        .map(|pairs| pairs.into_iter().collect())
}

fn encode_layout(layout: &Layout<Item>) -> Option<Value> {
    let ingredients = layout
        .ingredients
        .iter()
        .map(|ingredient| {
            Some(Value::Compound(Compound::from([
                ("amount".into(), long(ingredient.amount)?),
                (
                    "inputs".into(),
                    Value::List(ingredient.inputs.iter().map(Item::encode).collect()),
                ),
            ])))
        })
        .collect::<Option<Vec<_>>>()?;
    let outputs: List<Item> = layout.outputs.iter().cloned().collect();
    let byproducts: List<Item> = layout.byproducts.iter().cloned().collect();
    Some(Value::Compound(Compound::from([
        ("ingredients".into(), Value::List(ingredients)),
        ("outputs".into(), encode_list(&outputs)?),
        ("byproducts".into(), encode_list(&byproducts)?),
        ("external".into(), Value::Byte(i8::from(layout.external))),
    ])))
}
fn decode_layout(fields: &Compound) -> Option<Layout<Item>> {
    let ingredients = entries(fields, "ingredients")?
        .iter()
        .map(|entry| {
            let entry = compound(entry)?;
            let inputs = entries(entry, "inputs")?
                .iter()
                .map(Item::decode)
                .collect::<Option<Vec<_>>>()?;
            Some(Ingredient {
                amount: get_long(entry, "amount").filter(|amount| *amount > 0)?,
                inputs: (!inputs.is_empty()).then_some(inputs)?,
            })
        })
        .collect::<Option<Vec<_>>>()?;
    let outputs = decode_list(fields, "outputs")?.entries().to_vec();
    if ingredients.is_empty() || outputs.is_empty() {
        return None;
    }
    Some(Layout {
        ingredients,
        outputs,
        byproducts: decode_list(fields, "byproducts")?.entries().to_vec(),
        external: get_flag(fields, "external")?,
    })
}

fn encode_task(task: &Task<Item>) -> Option<Value> {
    let patterns = task
        .patterns
        .iter()
        .map(|pattern| {
            let ingredients = pattern
                .ingredients
                .iter()
                .map(|(index, used)| {
                    Some(Value::Compound(Compound::from([
                        ("index".into(), Value::Int(i32::try_from(*index).ok()?)),
                        ("resources".into(), encode_list(used)?),
                    ])))
                })
                .collect::<Option<Vec<_>>>()?;
            let mut progress = match &pattern.progress {
                Progress::Internal {
                    original,
                    remaining,
                } => Compound::from([
                    ("original".into(), long(*original)?),
                    ("remaining".into(), long(*remaining)?),
                ]),
                Progress::External(state) => Compound::from([
                    ("expected".into(), encode_list(&state.expected_outputs)?),
                    ("original".into(), long(state.original_iterations)?),
                    ("toSend".into(), long(state.iterations_to_send)?),
                    ("received".into(), long(state.iterations_received)?),
                    (
                        "interceptedAnything".into(),
                        Value::Byte(i8::from(state.intercepted_anything)),
                    ),
                    (
                        "interceptedIteration".into(),
                        Value::Byte(i8::from(state.intercepted_iteration)),
                    ),
                    (
                        "lastSinkResult".into(),
                        Value::Byte(state.last_sink_result.map_or(-1, sink_result_id)),
                    ),
                    (
                        "pendingSinks".into(),
                        Value::List(
                            state
                                .pending_sinks
                                .iter()
                                .map(|&sink| long(sink))
                                .collect::<Option<Vec<_>>>()?,
                        ),
                    ),
                    (
                        "sinkIndex".into(),
                        Value::Int(i32::try_from(state.sink_index).ok()?),
                    ),
                    ("simulated".into(), encode_list(&state.simulated_inputs)?),
                ]),
            };
            if let Progress::External(state) = &pattern.progress
                && let Some(details) = &state.last_sink_details
            {
                progress.insert(
                    "lastSinkDetails".into(),
                    Value::Compound(Compound::from([
                        ("name".into(), Value::String(details.name.clone())),
                        ("stack".into(), details.stack.encode()),
                    ])),
                );
            }
            Some(Value::Compound(Compound::from([
                ("layout".into(), encode_layout(&pattern.layout)?),
                ("root".into(), Value::Byte(i8::from(pattern.root))),
                ("ingredients".into(), Value::List(ingredients)),
                ("progress".into(), Value::Compound(progress)),
            ])))
        })
        .collect::<Option<Vec<_>>>()?;
    Some(Value::Compound(Compound::from([
        ("resource".into(), task.resource.encode()),
        ("amount".into(), long(task.amount)?),
        ("patterns".into(), Value::List(patterns)),
        ("initial".into(), encode_list(&task.initial_requirements)?),
        ("internal".into(), encode_list(&task.internal)?),
        ("state".into(), Value::Byte(task_state_id(task.state))),
        ("cancelled".into(), Value::Byte(i8::from(task.cancelled))),
        ("id".into(), long(task.id)?),
        ("started".into(), long(task.started)?),
        ("completedWeight".into(), long(task.completed_weight)?),
    ])))
}

fn decode_task(value: &Value) -> Option<Task<Item>> {
    let fields = compound(value)?;
    let patterns = entries(fields, "patterns")?
        .iter()
        .map(|entry| {
            let entry = compound(entry)?;
            let layout = decode_layout(compound(entry.get("layout")?)?)?;
            let mut ingredients = std::collections::BTreeMap::new();
            for used in entries(entry, "ingredients")? {
                let used = compound(used)?;
                let Value::Int(index) = used.get("index")? else {
                    return None;
                };
                let index = usize::try_from(*index)
                    .ok()
                    .filter(|index| *index < layout.ingredients.len())?;
                ingredients.insert(index, decode_list(used, "resources")?);
            }
            let progress = compound(entry.get("progress")?)?;
            let saved_simulated = progress.contains_key("simulated");
            let progress = if layout.external {
                let Value::Byte(last) = progress.get("lastSinkResult")? else {
                    return None;
                };
                let Value::Int(sink_index) = progress.get("sinkIndex")? else {
                    return None;
                };
                Progress::External(External {
                    expected_outputs: decode_list(progress, "expected")?,
                    original_iterations: get_long(progress, "original")?,
                    iterations_to_send: get_long(progress, "toSend")?,
                    iterations_received: get_long(progress, "received")?,
                    intercepted_anything: get_flag(progress, "interceptedAnything")?,
                    intercepted_iteration: get_flag(progress, "interceptedIteration")?,
                    last_sink_result: match *last {
                        -1 => None,
                        id => Some(sink_result(id)?),
                    },
                    last_sink_details: match progress.get("lastSinkDetails") {
                        None => None,
                        Some(details) => {
                            let details = compound(details)?;
                            let Value::String(name) = details.get("name")? else {
                                return None;
                            };
                            Some(SinkDetails {
                                name: name.clone(),
                                stack: Item::decode(details.get("stack")?)?,
                            })
                        }
                    },
                    pending_sinks: entries(progress, "pendingSinks")?
                        .iter()
                        .map(|sink| match sink {
                            Value::Long(sink) => u64::try_from(*sink).ok(),
                            _ => None,
                        })
                        .collect::<Option<std::collections::VecDeque<_>>>()?,
                    sink_index: usize::try_from(*sink_index).ok()?,
                    simulated_inputs: if progress.contains_key("simulated") {
                        decode_list(progress, "simulated")?
                    } else {
                        List::default()
                    },
                })
            } else {
                Progress::Internal {
                    original: get_long(progress, "original")?,
                    remaining: get_long(progress, "remaining")?,
                }
            };
            let mut pattern = TaskPattern {
                layout,
                root: get_flag(entry, "root")?,
                ingredients,
                progress,
            };
            // Saved before the monitor: the next iteration's inputs stand in.
            if !saved_simulated {
                let simulated = pattern.iteration_inputs(false).unwrap_or_default();
                if let Progress::External(state) = &mut pattern.progress {
                    state.simulated_inputs = simulated;
                }
            }
            Some(pattern)
        })
        .collect::<Option<Vec<_>>>()?;
    let Value::Byte(state) = fields.get("state")? else {
        return None;
    };
    Some(Task {
        resource: Item::decode(fields.get("resource")?)?,
        amount: get_long(fields, "amount")?,
        patterns,
        initial_requirements: decode_list(fields, "initial")?,
        internal: decode_list(fields, "internal")?,
        state: task_state(*state)?,
        cancelled: get_flag(fields, "cancelled")?,
        id: get_long(fields, "id").unwrap_or_else(new_task_id),
        started: get_long(fields, "started").unwrap_or_else(now_millis),
        completed_weight: get_long(fields, "completedWeight").unwrap_or(0),
    })
}

const TASK_STATES: [TaskState; 5] = [
    TaskState::Ready,
    TaskState::ExtractingInitialResources,
    TaskState::Running,
    TaskState::ReturningInternalStorage,
    TaskState::Completed,
];
fn task_state_id(state: TaskState) -> i8 {
    TASK_STATES
        .iter()
        .position(|saved| *saved == state)
        .and_then(|index| i8::try_from(index).ok())
        .unwrap_or(0)
}
fn task_state(id: i8) -> Option<TaskState> {
    TASK_STATES.get(usize::try_from(id).ok()?).copied()
}
const SINK_RESULTS: [SinkResult; 4] = [
    SinkResult::Accepted,
    SinkResult::Rejected,
    SinkResult::Skipped,
    SinkResult::Locked,
];
fn sink_result_id(result: SinkResult) -> i8 {
    SINK_RESULTS
        .iter()
        .position(|saved| *saved == result)
        .and_then(|index| i8::try_from(index).ok())
        .unwrap_or(0)
}
fn sink_result(id: i8) -> Option<SinkResult> {
    SINK_RESULTS.get(usize::try_from(id).ok()?).copied()
}

pub fn load(world: World<'_>, site: Pos) -> Option<Autocrafter> {
    from_nbt(&world.entity_snapshot(site)?.nbt)
}
pub fn update<T>(
    world: World<'_>,
    site: Pos,
    mutate: impl FnOnce(&mut Autocrafter) -> Option<T>,
) -> Option<T> {
    let (snapshot, bytes, out) = prepare_update(world, site, mutate)?;
    world.compare_entity(site, &snapshot, &bytes).then_some(out)
}

pub fn prepare_update<T>(
    world: World<'_>,
    site: Pos,
    mutate: impl FnOnce(&mut Autocrafter) -> Option<T>,
) -> Option<(EntitySnapshot, Vec<u8>, T)> {
    let snapshot = world.entity_snapshot(site)?;
    let mut root: Compound = fastnbt::from_bytes(&snapshot.nbt).ok()?;
    let mut autocrafter = Autocrafter::decode(&root)?;
    let out = mutate(&mut autocrafter)?;
    autocrafter.encode(&mut root)?;
    let bytes = fastnbt::to_bytes(&root).ok()?;
    Some((snapshot, bytes, out))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn item(id: &str) -> Stack {
        Stack::parse(
            &fastnbt::to_bytes(&Compound::from([
                ("id".into(), Value::String(id.into())),
                ("count".into(), Value::Int(1)),
            ]))
            .unwrap(),
        )
        .unwrap()
    }
    fn recipe() -> RecipePattern {
        let mut grid = Pattern::default();
        for index in 0..9 {
            assert!(grid.set(index, Some(&item("minecraft:diamond"))));
        }
        RecipePattern::from_live(
            grid,
            &RecipeMatch {
                id: Some("minecraft:diamond_block".into()),
                serializer: "minecraft:crafting_shaped".into(),
                result: item("minecraft:diamond_block").raw,
            },
        )
        .unwrap()
    }
    #[test]
    fn pattern_item_preserves_exact_3x3_recipe_and_identity() {
        let pattern = recipe();
        let item = pattern.item_data().unwrap();
        let restored = RecipePattern::from_item_data(&item).unwrap();
        assert!(restored.same_recipe(&pattern));
        let item_stack = pattern.item_stack().unwrap();
        let item = Stack::parse(&item_stack).unwrap();
        assert_eq!(item.id, "refinedstorage:pattern");
        let Value::Compound(components) = item.key.get("components").unwrap() else {
            unreachable!()
        };
        let Value::Compound(data) = components.get("minecraft:custom_data").unwrap() else {
            unreachable!()
        };
        let Value::ByteArray(bytes) = data.get("moddedmc:data").unwrap() else {
            unreachable!()
        };
        assert!(
            RecipePattern::from_item_data(&bytes.iter().map(|&b| b as u8).collect::<Vec<_>>())
                .unwrap()
                .same_recipe(&pattern)
        );
        let changed = RecipeMatch {
            result: Stack::parse(&pattern.result.raw)
                .unwrap()
                .with_count(2)
                .unwrap(),
            id: pattern.id.clone(),
            serializer: pattern.serializer.clone(),
        };
        assert!(!pattern.matches(&changed));
        assert!(RecipePattern::from_item_data(b"corrupt").is_none());
    }
    #[test]
    fn tasks_survive_restart_and_patterns_eject_while_running() {
        let pattern = recipe();
        let diamond = Item(item("minecraft:diamond"));
        let block = Item(item("minecraft:diamond_block"));
        let layout = Layout {
            ingredients: vec![Ingredient {
                amount: 9,
                inputs: vec![diamond.clone()],
            }],
            outputs: vec![(block.clone(), 1)],
            byproducts: Vec::new(),
            external: false,
        };
        struct One(Layout<Item>);
        impl crate::task::Repository<Item> for One {
            fn by_output(&self, _: &Item) -> Vec<usize> {
                vec![0]
            }
            fn layout(&self, _: usize) -> &Layout<Item> {
                &self.0
            }
        }
        let repository = One(layout.clone());
        // Two ingredient choices: after one iteration the diamonds are spent
        // and stay saved at zero, which must still load after a restart.
        let emerald = Item(item("minecraft:emerald"));
        let mut either = layout;
        either.ingredients[0].inputs.push(emerald.clone());
        let mut stored: List<Item> = [(diamond.clone(), 9), (emerald.clone(), 9)]
            .into_iter()
            .collect();
        let choices = One(either);
        let plan = crate::task::calculate_plan(&choices, &stored, &block, 2).unwrap();
        let mut task = Task::new(&choices, plan);
        struct Shelf<'a>(&'a mut List<Item>);
        impl crate::task::Storage<Item> for Shelf<'_> {
            fn extract(&mut self, resource: &Item, amount: u64) -> u64 {
                let taken = self.0.get(resource).min(amount);
                self.0.remove(resource, taken);
                taken
            }
            fn insert(&mut self, resource: &Item, amount: u64) -> u64 {
                self.0.add(resource, amount);
                amount
            }
        }
        struct None_;
        impl crate::task::Sinks<Item> for None_ {
            fn count(&mut self, _: &Layout<Item>) -> usize {
                0
            }
            fn insert(
                &mut self,
                _: &Layout<Item>,
                _: usize,
                _: &[(Item, u64)],
                _: bool,
            ) -> SinkResult {
                SinkResult::Skipped
            }
            fn id(&mut self, _: &Layout<Item>, _: usize) -> u64 {
                0
            }
            fn received(&mut self, _: &Layout<Item>, _: u64) {}
        }
        task.step(&mut Shelf(&mut stored), &mut None_, &mut |_| 1);
        task.step(&mut Shelf(&mut stored), &mut None_, &mut |_| 1);
        task.id = 7;
        task.started = 9;
        let mut spent = Autocrafter::default();
        assert!(spent.add_task(task));
        let mut saved = Compound::new();
        spent.encode(&mut saved).unwrap();
        let mut resumed = Autocrafter::decode(&saved).unwrap();
        let (a, b) = (&resumed.tasks[0], &spent.tasks[0]);
        assert_eq!(
            (a.id, a.started, a.completed_weight),
            (b.id, b.started, b.completed_weight)
        );
        resumed.tasks[0].step(&mut Shelf(&mut stored), &mut None_, &mut |_| 1);
        assert_eq!(resumed.tasks[0].state, TaskState::Completed);
        assert_eq!(stored.get(&block), 2);
        let stored: List<Item> = [(diamond, 18)].into_iter().collect();
        let plan = crate::task::calculate_plan(&repository, &stored, &block, 2).unwrap();
        let mut state = Autocrafter::default();
        assert!(state.install(Installed::Crafting(pattern.clone())));
        assert!(!state.install(Installed::Crafting(pattern.clone())));
        assert!(state.add_task(Task::new(&repository, plan)));
        let mut nbt = Compound::from([("foreign".into(), Value::Int(77))]);
        state.encode(&mut nbt).unwrap();
        let roundtrip: Compound = fastnbt::from_bytes(&fastnbt::to_bytes(&nbt).unwrap()).unwrap();
        let mut restored = Autocrafter::decode(&roundtrip).unwrap();
        assert_eq!(roundtrip.get("foreign"), Some(&Value::Int(77)));
        assert_eq!(restored.tasks, state.tasks);
        assert_eq!(restored.tasks_for(&block.0), 1);
        assert!(
            restored
                .eject(0)
                .unwrap()
                .same(&Installed::Crafting(pattern))
        );
        assert!(restored.cancel_newest(&block.0));
        assert!(!restored.cancel_newest(&block.0));
        assert_eq!(restored.tasks[0].state, TaskState::ReturningInternalStorage);
    }
    #[test]
    fn version_one_keeps_patterns_and_drops_repeat_counts() {
        let pattern = recipe();
        let old = Compound::from([(
            KEY.into(),
            Value::Compound(Compound::from([
                ("version".into(), Value::Int(1)),
                (
                    "jobs".into(),
                    Value::List(vec![Value::Compound(Compound::from([
                        ("pending".into(), Value::Int(3)),
                        ("pattern".into(), Value::Compound(pattern.fields().unwrap())),
                    ]))]),
                ),
            ])),
        )]);
        let state = Autocrafter::decode(&old).unwrap();
        assert!(state.patterns[0].same(&Installed::Crafting(pattern)));
        assert!(state.tasks.is_empty());
    }
    #[test]
    fn autocrafter_redstone_enablement_survives_restart_and_is_opt_in() {
        let mut state = Autocrafter::default();
        assert!(state.enabled(false));
        state.redstone = Redstone::High;
        assert!(!state.enabled(false));
        assert!(state.enabled(true));
        let mut root = Compound::new();
        state.encode(&mut root).unwrap();
        let roundtrip: Compound = fastnbt::from_bytes(&fastnbt::to_bytes(&root).unwrap()).unwrap();
        let restored = Autocrafter::decode(&roundtrip).unwrap();
        assert_eq!(restored.redstone, Redstone::High);
        assert!(!restored.enabled(false));
        state.redstone = Redstone::Low;
        state.encode(&mut root).unwrap();
        let low = Autocrafter::decode(&root).unwrap();
        assert!(low.enabled(false));
        assert!(!low.enabled(true));
        assert!(!low.same_settings(&restored));
        let mut old = roundtrip;
        if let Some(Value::Compound(saved)) = old.get_mut(KEY) {
            saved.remove("needsSignal");
        }
        assert!(Autocrafter::decode(&old).unwrap().enabled(false));
    }

    #[test]
    fn stonecutter_and_smithing_patterns_survive_the_item_and_the_autocrafter() {
        let slab = Stack::parse(&item("minecraft:stone_slab").with_count(2).unwrap()).unwrap();
        let patterns = [
            Installed::Stonecutter(StonecutterPattern {
                input: item("minecraft:stone"),
                output: slab,
            }),
            Installed::SmithingTable(SmithingPattern {
                template: item("minecraft:netherite_upgrade_smithing_template"),
                base: item("minecraft:diamond_sword"),
                addition: item("minecraft:netherite_ingot"),
                result: item("minecraft:netherite_sword"),
            }),
        ];
        let mut state = Autocrafter::default();
        for pattern in &patterns {
            let restored = Installed::from_item_data(&pattern.item_data().unwrap()).unwrap();
            assert!(restored.same(pattern));
            assert!(state.install(restored));
        }
        assert!(!patterns[0].same(&patterns[1]));
        let Installed::Stonecutter(cut) = &patterns[0] else {
            unreachable!("built as a stonecutter pattern");
        };
        assert_eq!(
            cut.output.count, 2,
            "the result count is part of the pattern"
        );
        let mut root = Compound::new();
        state.encode(&mut root).unwrap();
        let restored = Autocrafter::decode(&root).unwrap();
        assert_eq!(restored.patterns.len(), 2);
        assert!(
            restored
                .patterns
                .iter()
                .zip(&patterns)
                .all(|(a, b)| a.same(b))
        );
    }

    #[test]
    fn speed_upgrades_are_saved_and_bounded() {
        let mut state = Autocrafter::default();
        let mut marked = item(SPEED_UPGRADE).key;
        marked.insert("count".into(), Value::Int(1));
        marked.insert(
            "components".into(),
            Value::Compound(Compound::from([(
                "minecraft:custom_data".into(),
                Value::Compound(Compound::from([("Marker".into(), Value::Int(42))])),
            )])),
        );
        let marked = Stack::parse(&fastnbt::to_bytes(&marked).unwrap()).unwrap();
        assert!(state.install_upgrade(&item(SPEED_UPGRADE)));
        assert!(state.install_upgrade(&marked));
        assert!(state.install_upgrade(&item(SPEED_UPGRADE)));
        let mut root = Compound::new();
        state.encode(&mut root).unwrap();
        let restored = Autocrafter::decode(&root).unwrap();
        assert_eq!(restored.speed_upgrades(), 3);
        assert!(restored.upgrades[1].same_item(&marked));
        assert!(state.same_settings(&restored));
        let Some(Value::Compound(saved)) = root.get_mut(KEY) else {
            unreachable!("encode writes the compound");
        };
        saved.insert("speedUpgrades".into(), Value::Byte(5));
        assert!(Autocrafter::decode(&root).is_none());
        if let Some(Value::Compound(saved)) = root.get_mut(KEY) {
            saved.insert("speedUpgrades".into(), Value::Byte(3));
            saved.remove("upgrades");
        }
        let legacy = Autocrafter::decode(&root).unwrap();
        assert_eq!(legacy.speed_upgrades(), 3);
        assert!(
            legacy
                .upgrades
                .iter()
                .all(|upgrade| upgrade.same_item(&item(SPEED_UPGRADE)))
        );
        if let Some(Value::Compound(saved)) = root.get_mut(KEY) {
            saved.remove("speedUpgrades");
        }
        assert_eq!(Autocrafter::decode(&root).unwrap().speed_upgrades(), 0);
    }

    #[test]
    fn lock_modes_follow_the_source_transitions() {
        let mut state = Autocrafter::default();
        state.set_lock_mode(LockMode::UntilRedstonePulseReceived);
        assert!(state.accepted(|| None));
        state.update_locked(true, || None);
        assert!(state.locked);
        // The falling edge of the pulse unlocks, not the rising one.
        assert!(state.update_locked(false, || None));
        assert!(!state.locked);
        state.set_lock_mode(LockMode::UntilAllOutputsAreReceived);
        state.accepted(|| None);
        state.update_locked(true, || None);
        assert!(state.locked && state.received() && !state.locked);
        state.set_lock_mode(LockMode::UntilConnectedMachineIsEmpty);
        state.update_locked(false, || Some(false));
        assert!(state.locked);
        state.update_locked(false, || None);
        assert!(!state.locked);
        state.set_lock_mode(LockMode::UntilHighRedstoneSignal);
        state.update_locked(false, || None);
        let mut root = Compound::new();
        state.encode(&mut root).unwrap();
        let restored = Autocrafter::decode(&root).unwrap();
        assert_eq!(restored.lock_mode, LockMode::UntilHighRedstoneSignal);
        assert!(restored.locked);
        assert_eq!(LockMode::UntilLowRedstoneSignal.toggle(), LockMode::Never);
    }
}
