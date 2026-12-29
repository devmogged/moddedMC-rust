//! Native persisted storage-link/import/export item filters. Java's default filter matches
//! the item type; the NBT toggle additionally requires equal components. Link and import
//! cables start as deny lists, while export cables start as empty allow lists.

use crate::{
    release_layouts::{CABLE_UPGRADE_LIMIT, CABLE_UPGRADE_SLOTS},
    release_saved_fields as saved_fields,
    stack::Stack,
};
use fastnbt::Value;
use moddedmc_api::{
    Pos,
    content::{EntitySnapshot, World},
};
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex},
};

const MAX_FILTER_CACHE: usize = 4096;

struct CachedFilter {
    block: String,
    incarnation: u64,
    nbt: Vec<u8>,
    filter: Filter,
}

static FILTER_CACHE: LazyLock<Mutex<HashMap<(usize, Pos), CachedFilter>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

type Compound = HashMap<String, Value>;
const KEY: &str = "storagenetwork_filter";
pub(super) const MAX_FILTERS: usize = crate::release_layouts::CABLE_DEFAULT_FILTER_SLOTS;
// A stackable rack needs different pickup and merge semantics.
const _: () = assert!(CABLE_UPGRADE_LIMIT == 1 && CABLE_UPGRADE_SLOTS <= 6);
// The native absent OperationRule derives zero; a changed shared release default needs review.
const _: () = assert!(saved_fields::LIMIT_DEFAULT == 0);

/// Only canonical NBT booleans are valid persisted cable policy. Accepting
/// arbitrary nonzero bytes could silently turn a corrupted deny list into an
/// allow list or enable a redstone-gated automation port after restart.
fn saved_flag(value: &Value) -> Option<bool> {
    match value {
        Value::Byte(0) => Some(false),
        Value::Byte(1) => Some(true),
        _ => None,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Upgrade {
    Speed,
    Slow,
    Stack,
    Single,
    Stock,
    Operation,
    Void,
    Chunkload,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Comparison {
    #[default]
    Less,
    Equal,
    Greater,
}

impl Comparison {
    pub fn next(self) -> Self {
        match self {
            Self::Less => Self::Equal,
            Self::Equal => Self::Greater,
            Self::Greater => Self::Less,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Less => "<",
            Self::Equal => "=",
            Self::Greater => ">",
        }
    }
    fn id(self) -> &'static str {
        match self {
            Self::Less => "less",
            Self::Equal => "equal",
            Self::Greater => "greater",
        }
    }
    fn parse(id: &str) -> Option<Self> {
        match id {
            "less" => Some(Self::Less),
            "equal" => Some(Self::Equal),
            "greater" => Some(Self::Greater),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct OperationRule {
    pub item: Option<Stack>,
    pub limit: u32,
    pub comparison: Comparison,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProcessPhase {
    Exporting,
    Importing,
}

impl ProcessPhase {
    /// The released output matcher ignores NBT; input does not when NBT is enabled.
    /// Only a single ordinary, component-bearing vanilla alternate is admitted
    /// by the live Processing Cable. An exact input/output remains unchanged.
    pub(crate) fn component_alternate(self, nbt: bool, sample: &Stack, paid: &Stack) -> bool {
        (self == Self::Importing || !nbt)
            && paid.id == sample.id
            && paid.id.starts_with("minecraft:")
            && !sample.same_item(paid)
            && matches!(paid.key.get("components"), Some(Value::Compound(data)) if !data.is_empty())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EscrowSource {
    pub position: Pos,
    pub face: u8,
    /// Absent in old saves and for sources in the cable's own dimension.
    pub dimension: Option<String>,
}

impl EscrowSource {
    pub fn new(endpoint: crate::topology::Endpoint, dimension: Option<&str>) -> Self {
        Self {
            position: endpoint.target,
            face: endpoint.face,
            dimension: dimension.map(str::to_owned),
        }
    }

    pub fn is_at(&self, position: Pos, dimension: Option<&str>) -> bool {
        self.position == position && self.dimension.as_deref() == dimension
    }
}

/// The stage cursor counts occupied samples in grid order. Older saves and
/// machine imports have no gaps, so only sparse grids need a slot mask.
#[derive(Clone, Copy, Debug, Default)]
pub struct SampleSlots<const SIZE: usize = { crate::PROCESS_GHOSTS }>(u32);

impl<const SIZE: usize> SampleSlots<SIZE> {
    fn decode(value: Option<&Value>) -> Option<Self> {
        match value {
            None => Some(Self::default()),
            Some(Value::Int(mask)) if (1..1 << SIZE).contains(mask) => Some(Self(*mask as u32)),
            _ => None,
        }
    }

    fn valid(self, len: usize) -> bool {
        self.0 == 0 || self.0.count_ones() as usize == len
    }

    fn mask(self, len: usize) -> u32 {
        if self.0 == 0 { (1 << len) - 1 } else { self.0 }
    }

    pub fn first_empty(self, len: usize) -> Option<usize> {
        let slot = self.mask(len).trailing_ones() as usize;
        (slot < SIZE).then_some(slot)
    }

    pub fn index(self, len: usize, slot: usize) -> Option<usize> {
        let mask = self.mask(len);
        (mask & (1 << slot) != 0).then(|| (mask & ((1 << slot) - 1)).count_ones() as usize)
    }

    pub fn insert(&mut self, samples: &mut Vec<Stack>, slot: usize, item: Stack) -> bool {
        if slot >= SIZE || self.index(samples.len(), slot).is_some() {
            return false;
        }
        let mask = self.mask(samples.len()) | (1 << slot);
        let index = (mask & ((1 << slot) - 1)).count_ones() as usize;
        samples.insert(index, item);
        self.0 = mask;
        true
    }

    pub fn remove(&mut self, samples: &mut Vec<Stack>, slot: usize) -> bool {
        let Some(index) = self.index(samples.len(), slot) else {
            return false;
        };
        self.0 = self.mask(samples.len()) & !(1 << slot);
        samples.remove(index);
        true
    }

    fn save(self, state: &mut Compound, key: &str) {
        if self.0 != 0 && self.0 & (self.0 + 1) != 0 {
            state.insert(key.into(), Value::Int(self.0 as i32));
        }
    }
}

#[derive(Clone, Debug)]
pub struct ProcessPlan {
    pub input_slots: SampleSlots,
    pub output_slots: SampleSlots,
    pub outputs: Vec<Stack>,
    pub phase: ProcessPhase,
    /// Current machine filter, or the exact Crafter destination while an item is in transit.
    pub index: usize,
    /// Units already moved for this precise phase/index. A partial host
    /// transfer must survive restart before the stage can advance.
    pub progress: u32,
    pub pending: u32,
    pub always_active: bool,
    pub input_face: u8,
    pub output_face: u8,
    /// Optional row-major 3x3 pattern for feeding a vanilla Crafter. An empty
    /// vector means the processing cable is in its ordinary machine mode.
    pub crafting_grid: Vec<Option<Stack>>,
    /// Next pattern cell configured by right-clicking with an ingredient.
    /// Nine means the cursor is past the final cell.
    pub crafting_cursor: u8,
    /// The Crafter currently contains at least part of this pattern. Keep the
    /// recipe locked until its grid empties after crafting or manual clearing.
    pub crafting_loaded: bool,
    /// An item removed from one physical inventory while a processing transfer
    /// is in flight. It is delivered before another source slot can be debited.
    pub escrow: Option<Stack>,
    /// Physical inventory identity used to avoid delivering the escrow back
    /// into its original container after a restart.
    pub escrow_source: Option<EscrowSource>,
}

impl Default for ProcessPlan {
    fn default() -> Self {
        Self {
            input_slots: SampleSlots::default(),
            output_slots: SampleSlots::default(),
            outputs: Vec::new(),
            phase: ProcessPhase::Exporting,
            index: 0,
            progress: 0,
            pending: 0,
            always_active: false,
            input_face: 1,
            output_face: 0,
            crafting_grid: Vec::new(),
            crafting_cursor: 0,
            crafting_loaded: false,
            escrow: None,
            escrow_source: None,
        }
    }
}

impl ProcessPlan {
    pub fn active(&self) -> bool {
        self.always_active || self.pending > 0
    }

    /// Only an unfinished stage of the *current* configured recipe may be
    /// resumed after loading the cable's block entity. A stale index or a
    /// progress count already equal to the required amount would otherwise
    /// let the next transfer reinterpret prior machine input as another job.
    /// Newly placed / partially configured idle cables have no input yet.
    pub fn valid_stage(&self, inputs: &[Stack], nbt: bool, ordinary_process: bool) -> bool {
        if self.input_face >= 6
            || self.output_face >= 6
            || !self.input_slots.valid(inputs.len())
            || !self.output_slots.valid(self.outputs.len())
        {
            return false;
        }
        if self.crafting_grid.is_empty() {
            if self.crafting_cursor != 0 || self.crafting_loaded {
                return false;
            }
        } else if self.crafting_grid.len() != 9
            || self.crafting_cursor > 9
            || self
                .crafting_grid
                .iter()
                .flatten()
                .any(|item| item.count != 1)
            || (self.crafting_loaded && self.crafting_grid.iter().all(Option::is_none))
            || self.phase != ProcessPhase::Exporting
            || self.progress != 0
        {
            return false;
        } else {
            return match (&self.escrow, &self.escrow_source) {
                (None, None) => self.index == 0,
                (Some(item), Some(source)) => {
                    self.crafting_loaded
                        && source.face < 6
                        && item.count == 1
                        && self
                            .crafting_grid
                            .get(self.index)
                            .and_then(Option::as_ref)
                            .is_some_and(|cell| cell.same_item(item))
                }
                _ => false,
            };
        }
        if let Some(escrow) = &self.escrow {
            let Some(source) = &self.escrow_source else {
                return false;
            };
            let required = match self.phase {
                ProcessPhase::Exporting => inputs.get(self.index),
                ProcessPhase::Importing => self.outputs.get(self.index),
            };
            if source.face >= 6
                || !required.is_some_and(|item| {
                    let remaining = item.count.saturating_sub(self.progress);
                    escrow.count > 0
                        && (item.same_item(escrow) && escrow.count <= remaining
                            || ordinary_process
                                && source.dimension.is_none()
                                && (self.phase == ProcessPhase::Exporting
                                    || source.face == self.output_face)
                                && escrow.count == remaining
                                && self.phase.component_alternate(nbt, item, escrow))
                })
            {
                return false;
            }
        } else if self.escrow_source.is_some() {
            return false;
        }
        match self.phase {
            ProcessPhase::Exporting => match inputs.get(self.index) {
                Some(required) => self.progress < required.count,
                None => inputs.is_empty() && self.index == 0 && self.progress == 0,
            },
            ProcessPhase::Importing => {
                !inputs.is_empty()
                    && self
                        .outputs
                        .get(self.index)
                        .is_some_and(|required| self.progress < required.count)
            }
        }
    }

    /// Replacing a recipe or changing the machine face after any part of its
    /// input has been staged would discard the durable stage cursor while
    /// those items remain in the actual machine. Even at zero progress, an
    /// Importing stage has already exported all its ingredients.
    pub fn can_reconfigure(&self) -> bool {
        if self.escrow.is_some() {
            return false;
        }
        if !self.crafting_grid.is_empty() {
            return !self.crafting_loaded && self.pending == 0;
        }
        self.phase == ProcessPhase::Exporting && self.index == 0 && self.progress == 0
    }

    /// Both entry points record one exact ingredient and leave the original alone.
    pub fn set_crafting_cell(&mut self, index: usize, held: Option<&Stack>) -> bool {
        let Some(cell) = self.crafting_grid.get_mut(index) else {
            return false;
        };
        if let Some(held) = held {
            let Some(sample) = held.with_count(1).and_then(|raw| Stack::parse(&raw)) else {
                return false;
            };
            *cell = Some(sample);
            self.crafting_cursor = (index + 1) as u8;
        } else if cell.take().is_some() {
            self.crafting_cursor = index as u8;
        } else {
            return false;
        }
        true
    }

    pub fn same_crafting_config(&self, other: &Self) -> bool {
        self.input_face == other.input_face
            && self.output_face == other.output_face
            && self.always_active == other.always_active
            && self.phase == other.phase
            && self.index == other.index
            && self.progress == other.progress
            && self.crafting_cursor == other.crafting_cursor
            && self.crafting_grid.len() == other.crafting_grid.len()
            && self
                .crafting_grid
                .iter()
                .zip(&other.crafting_grid)
                .all(|(left, right)| match (left, right) {
                    (None, None) => true,
                    (Some(left), Some(right)) => left.count == right.count && left.same_item(right),
                    _ => false,
                })
            && match (&self.escrow, &other.escrow) {
                (None, None) => true,
                (Some(left), Some(right)) => left.count == right.count && left.same_item(right),
                _ => false,
            }
            && self.escrow_source == other.escrow_source
    }

    /// Switching off continuous mode must finish a cycle whose real inputs
    /// have already entered the machine. It is then stopped automatically.
    pub fn toggle_always_active(&mut self) {
        if self.always_active && self.pending == 0 && !self.can_reconfigure() {
            self.pending = 1;
        }
        self.always_active = !self.always_active;
    }

    pub fn advanced(&mut self, inputs: usize, required: u32, moved: u32) {
        if moved == 0 || required == 0 {
            return;
        }
        self.progress = self.progress.saturating_add(moved).min(required);
        if self.progress < required {
            return;
        }
        self.progress = 0;
        self.index += 1;
        let count = match self.phase {
            ProcessPhase::Exporting => inputs,
            ProcessPhase::Importing => self.outputs.len(),
        };
        if self.index >= count {
            self.index = 0;
            match self.phase {
                ProcessPhase::Exporting => self.phase = ProcessPhase::Importing,
                ProcessPhase::Importing => {
                    self.phase = ProcessPhase::Exporting;
                    // A queued cycle has finished even when automatic mode was
                    // enabled during it. Otherwise toggling automatic mode on
                    // and later off replays that stale queue entry.
                    self.pending = self.pending.saturating_sub(1);
                }
            }
        }
    }
}

impl Upgrade {
    pub fn id(self) -> &'static str {
        match self {
            Self::Speed => "storagenetwork:speed_upgrade",
            Self::Slow => "storagenetwork:slow_upgrade",
            Self::Stack => "storagenetwork:stack_upgrade",
            Self::Single => "storagenetwork:single_upgrade",
            Self::Stock => "storagenetwork:stock_upgrade",
            Self::Operation => "storagenetwork:operation_upgrade",
            Self::Void => "storagenetwork:void_upgrade",
            Self::Chunkload => "storagenetwork:chunkload_upgrade",
        }
    }

    pub fn from_item(item: &str) -> Option<Self> {
        match item {
            "storagenetwork:speed_upgrade" => Some(Self::Speed),
            "storagenetwork:slow_upgrade" => Some(Self::Slow),
            "storagenetwork:stack_upgrade" => Some(Self::Stack),
            "storagenetwork:single_upgrade" => Some(Self::Single),
            "storagenetwork:stock_upgrade" => Some(Self::Stock),
            "storagenetwork:operation_upgrade" => Some(Self::Operation),
            "storagenetwork:void_upgrade" => Some(Self::Void),
            "storagenetwork:chunkload_upgrade" => Some(Self::Chunkload),
            _ => None,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Filter {
    pub allowlist: bool,
    pub nbt: bool,
    /// Smaller signed priorities are offered first; an ordinary Link is zero.
    pub priority: i32,
    /// The upstream connectable's needsRedstone flag. Unpowered ports pause only when set.
    pub needs_redstone: bool,
    /// CableIOMessage edits the stack independently of the comparison and limit.
    pub operation: OperationRule,
    pub filter_slots: SampleSlots<MAX_FILTERS>,
    pub process: ProcessPlan,
    pub patterns: Vec<Stack>,
    upgrade_slots: SampleSlots<CABLE_UPGRADE_SLOTS>,
    upgrades: Vec<Stack>,
}

impl Filter {
    pub fn samples_mut(&mut self, output: bool) -> (&mut SampleSlots, &mut Vec<Stack>) {
        if output {
            (&mut self.process.output_slots, &mut self.process.outputs)
        } else {
            (&mut self.process.input_slots, &mut self.patterns)
        }
    }

    pub fn defaults(block: &str) -> Self {
        Self {
            allowlist: block == "storagenetwork:export_kabel",
            nbt: false,
            priority: 0,
            needs_redstone: false,
            operation: OperationRule::default(),
            filter_slots: SampleSlots::default(),
            process: ProcessPlan::default(),
            patterns: Vec::new(),
            upgrade_slots: SampleSlots::default(),
            upgrades: Vec::new(),
        }
    }

    pub fn upgrade(&self, slot: usize) -> Option<&Stack> {
        let index = self.upgrade_slots.index(self.upgrades.len(), slot)?;
        self.upgrades.get(index)
    }

    pub fn remove_upgrade(&mut self, slot: usize) -> bool {
        self.upgrade_slots.remove(&mut self.upgrades, slot)
    }

    pub fn install(&mut self, slot: Option<usize>, item: &Stack) -> bool {
        let Some(slot) = slot.or_else(|| self.upgrade_slots.first_empty(self.upgrades.len()))
        else {
            return false;
        };
        let Some(single) = item
            .with_count(u32::from(CABLE_UPGRADE_LIMIT))
            .and_then(|bytes| Stack::parse(&bytes))
        else {
            return false;
        };
        Upgrade::from_item(&single.id).is_some()
            && self.upgrade_slots.insert(&mut self.upgrades, slot, single)
    }

    /// Upstream priority: single overrides stack, speed overrides slow.
    pub fn transfer_rate(&self) -> u32 {
        if self.has_upgrade(Upgrade::Single) {
            1
        } else if self.has_upgrade(Upgrade::Stack) {
            64
        } else {
            4
        }
    }

    pub fn interval(&self, base: u64) -> u64 {
        let speeds = self
            .upgrades
            .iter()
            .filter(|upgrade| upgrade.id == Upgrade::Speed.id())
            .count();
        let slows = self
            .upgrades
            .iter()
            .filter(|upgrade| upgrade.id == Upgrade::Slow.id())
            .count();
        if speeds > 0 {
            (base / (speeds as u64 + 1)).max(1)
        } else {
            base * (slows as u64 + 1)
        }
    }

    pub fn enabled(&self, powered: bool) -> bool {
        !self.needs_redstone || powered
    }

    pub fn has_upgrade(&self, upgrade: Upgrade) -> bool {
        self.upgrades.iter().any(|stack| stack.id == upgrade.id())
    }

    /// Stock upgrade target comes from the count of the matching ghost item. Upstream
    /// treats unconfigured items as a zero-item reserve for imports.
    pub fn stock_target(&self, candidate: &Stack) -> u32 {
        self.patterns
            .iter()
            .find(|pattern| self.matches(candidate, pattern))
            .map_or(0, |pattern| pattern.count)
    }

    /// Import stock quotas use exact item/components, independent of the
    /// configured admission matcher (FilterItemStackHandler.getStackCount).
    pub fn import_stock_surplus(&self, candidate: &Stack, exact_count: u32) -> u32 {
        let target = self
            .patterns
            .iter()
            .find(|pattern| candidate.same_item(pattern))
            .map_or(0, |pattern| pattern.count);
        exact_count.saturating_sub(target)
    }

    pub fn configure_operation(&mut self, item: Option<Stack>) -> bool {
        if !self.has_upgrade(Upgrade::Operation)
            || self
                .operation
                .item
                .as_ref()
                .map(|stack| (&stack.key, stack.count))
                == item.as_ref().map(|stack| (&stack.key, stack.count))
        {
            return false;
        }
        self.operation.item = item;
        true
    }

    /// No configured comparison is the source's no-op OP upgrade behavior.
    pub fn operation_allows(&self, count: u64) -> bool {
        if !self.has_upgrade(Upgrade::Operation) || self.operation.item.is_none() {
            return true;
        }
        let rule = &self.operation;
        let limit = u64::from(rule.limit);
        match rule.comparison {
            Comparison::Less => count < limit,
            Comparison::Equal => count == limit,
            Comparison::Greater => count > limit,
        }
    }

    pub fn matches(&self, candidate: &Stack, pattern: &Stack) -> bool {
        candidate.id == pattern.id && (!self.nbt || candidate.same_item(pattern))
    }

    pub fn allows(&self, item: &Stack) -> bool {
        let found = self
            .patterns
            .iter()
            .any(|pattern| self.matches(item, pattern));
        if self.allowlist { found } else { !found }
    }

    /// CableDataMessage and CableIOMessage both start over in slot order.
    /// Keep the first matching stack's count, even when a later copy is larger.
    pub fn import_samples(
        &mut self,
        source: &moddedmc_api::containers::Container<'_>,
    ) -> Option<()> {
        let slots = source.slots()?;
        if slots as usize > crate::inventory::MAX_SLOTS {
            return None;
        }
        self.patterns.clear();
        self.filter_slots = SampleSlots::default();
        let mut next = 0;
        while next < slots {
            let page = source.page(next, moddedmc_api::abi::MAX_CONTAINER_PAGE_SLOTS)?;
            if page.next <= next || page.next > slots {
                return None;
            }
            next = page.next;
            for (_, raw) in page.stacks {
                let item = Stack::parse(&raw)?;
                if item.count > 64 {
                    return None;
                }
                self.add(&item);
                if self.patterns.len() == MAX_FILTERS {
                    return Some(());
                }
            }
        }
        Some(())
    }

    /// Returns false if already present or the source's eighteen ghost slots are full.
    pub fn add(&mut self, item: &Stack) -> bool {
        if item.count > 64
            || self.patterns.len() >= MAX_FILTERS
            || self
                .patterns
                .iter()
                .any(|pattern| self.matches(item, pattern))
        {
            return false;
        }
        let Some(slot) = self.filter_slots.first_empty(self.patterns.len()) else {
            return false;
        };
        self.filter_slots
            .insert(&mut self.patterns, slot, item.clone())
    }

    pub fn remove(&mut self, item: &Stack) -> bool {
        let before = self.patterns.len();
        for slot in 0..MAX_FILTERS {
            if let Some(i) = self.filter_slots.index(self.patterns.len(), slot)
                && self.matches(item, &self.patterns[i])
            {
                self.filter_slots.remove(&mut self.patterns, slot);
            }
        }
        self.patterns.len() < before
    }

    /// Only installed upgrades and a real in-flight stack belong to the cable.
    /// Recipe samples and filter entries are copies.
    pub fn contents(block: &str, nbt: &[u8]) -> Option<Vec<Vec<u8>>> {
        let saved = Self::decode(block, &fastnbt::from_bytes(nbt).ok()?)?;
        let mut stacks: Vec<_> = saved.upgrades.into_iter().map(|item| item.raw).collect();
        if let Some(item) = saved.process.escrow {
            stacks.push(item.raw);
        }
        Some(stacks)
    }

    pub(crate) fn decode(block: &str, root: &Compound) -> Option<Self> {
        let saved = match root.get(KEY) {
            None => return Some(Self::defaults(block)),
            Some(Value::Compound(saved)) => saved,
            // Unexpected saved fields must never silently disable configured restrictions.
            _ => return None,
        };
        let allowlist = saved.get("allowlist").and_then(saved_flag)?;
        let nbt = saved.get("nbt").and_then(saved_flag)?;
        let priority = match saved.get("priority") {
            None => 0,
            Some(Value::Int(value)) => *value,
            _ => return None,
        };
        // Older native worlds did not persist this field and operated continuously.
        let needs_redstone = match saved.get("needsRedstone") {
            None => false,
            Some(value) => saved_flag(value)?,
        };
        let operation = match saved.get(saved_fields::CHILD_KEY) {
            None => OperationRule::default(),
            Some(Value::Compound(fields)) => {
                let limit = saved_fields::read_limit(fields)?;
                let Some(Value::String(cmp)) = fields.get("compare") else {
                    return None;
                };
                // Never mistake a damaged legacy restriction for an intentional clear.
                let item = match (fields.get("item"), fields.get("empty")) {
                    (Some(Value::Compound(raw)), None) => {
                        Some(Stack::parse(&fastnbt::to_bytes(raw).ok()?)?)
                    }
                    (None, Some(Value::Byte(1))) => None,
                    _ => return None,
                };
                OperationRule {
                    item,
                    limit: u32::try_from(limit).ok()?,
                    comparison: Comparison::parse(cmp)?,
                }
            }
            _ => return None,
        };
        let process = match saved.get("process") {
            None => ProcessPlan::default(),
            Some(Value::Compound(state)) => {
                let (
                    Some(Value::List(outputs)),
                    Some(Value::String(phase)),
                    Some(Value::Int(index)),
                    Some(Value::Int(pending)),
                    Some(Value::Byte(always)),
                    Some(Value::Byte(input_face)),
                    Some(Value::Byte(output_face)),
                ) = (
                    state.get("outputs"),
                    state.get("phase"),
                    state.get("index"),
                    state.get("pending"),
                    state.get("always"),
                    state.get("inputFace"),
                    state.get("outputFace"),
                )
                else {
                    return None;
                };
                if outputs.len() > crate::PROCESS_GHOSTS {
                    return None;
                }
                let mut decoded_outputs = Vec::with_capacity(outputs.len());
                for output in outputs {
                    let Value::Compound(raw) = output else {
                        return None;
                    };
                    let stack = Stack::parse(&fastnbt::to_bytes(raw).ok()?)?;
                    if stack.count > 64 {
                        return None;
                    }
                    decoded_outputs.push(stack);
                }
                let phase = match phase.as_str() {
                    "exporting" => ProcessPhase::Exporting,
                    "importing" => ProcessPhase::Importing,
                    _ => return None,
                };
                let index = usize::try_from(*index).ok()?;
                let progress = match state.get("progress") {
                    None => 0,
                    Some(Value::Int(value)) => u32::try_from(*value).ok()?,
                    _ => return None,
                };
                let pending = u32::try_from(*pending).ok()?;
                let input_face = u8::try_from(*input_face).ok()?;
                let output_face = u8::try_from(*output_face).ok()?;
                if input_face >= 6 || output_face >= 6 || index > 9 || progress > 64 {
                    return None;
                }
                let crafting_grid = match state.get("craftingGrid") {
                    None => Vec::new(),
                    Some(Value::List(cells)) if cells.is_empty() => Vec::new(),
                    Some(Value::List(cells)) if cells.len() == 9 => {
                        let mut grid = Vec::with_capacity(9);
                        for cell in cells {
                            match cell {
                                Value::Compound(raw)
                                    if raw.len() == 1
                                        && matches!(raw.get("empty"), Some(Value::Byte(1))) =>
                                {
                                    grid.push(None);
                                }
                                Value::Compound(raw) => {
                                    let item = Stack::parse(&fastnbt::to_bytes(raw).ok()?)?;
                                    if item.count != 1 {
                                        return None;
                                    }
                                    grid.push(Some(item));
                                }
                                _ => return None,
                            }
                        }
                        grid
                    }
                    _ => return None,
                };
                let crafting_cursor = match state.get("craftingCursor") {
                    None => 0,
                    Some(Value::Byte(value)) => u8::try_from(*value).ok()?,
                    _ => return None,
                };
                let crafting_loaded = match state.get("craftingLoaded") {
                    None => false,
                    Some(value) => saved_flag(value)?,
                };
                let escrow = match state.get("escrow") {
                    None => None,
                    Some(Value::Compound(raw)) => {
                        let item = Stack::parse(&fastnbt::to_bytes(raw).ok()?)?;
                        if item.count > 64 {
                            return None;
                        }
                        Some(item)
                    }
                    _ => return None,
                };
                let escrow_source = match state.get("escrowSource") {
                    None => None,
                    Some(Value::Compound(raw)) => {
                        let (
                            Some(Value::Int(x)),
                            Some(Value::Int(y)),
                            Some(Value::Int(z)),
                            Some(Value::Byte(face)),
                        ) = (raw.get("x"), raw.get("y"), raw.get("z"), raw.get("face"))
                        else {
                            return None;
                        };
                        let face = u8::try_from(*face).ok()?;
                        let dimension = match raw.get("dimension") {
                            None => None,
                            Some(Value::String(id)) if !id.is_empty() && id.len() <= 256 => {
                                Some(id.clone())
                            }
                            _ => return None,
                        };
                        (face < 6).then_some(EscrowSource {
                            position: Pos {
                                x: *x,
                                y: *y,
                                z: *z,
                            },
                            face,
                            dimension,
                        })
                    }
                    _ => return None,
                };
                ProcessPlan {
                    input_slots: SampleSlots::decode(state.get("inputSlots"))?,
                    output_slots: SampleSlots::decode(state.get("outputSlots"))?,
                    outputs: decoded_outputs,
                    phase,
                    index,
                    progress,
                    pending,
                    always_active: saved_flag(&Value::Byte(*always))?,
                    input_face,
                    output_face,
                    crafting_grid,
                    crafting_cursor,
                    crafting_loaded,
                    escrow,
                    escrow_source,
                }
            }
            _ => return None,
        };
        if block != "storagenetwork:process_kabel" && !process.crafting_grid.is_empty() {
            return None;
        }
        let Value::List(entries) = saved.get("patterns")? else {
            return None;
        };
        if entries.len() > MAX_FILTERS {
            return None;
        }
        let mut patterns = Vec::new();
        for entry in entries {
            let Value::Compound(tag) = entry else {
                return None;
            };
            let item = Stack::parse(&fastnbt::to_bytes(tag).ok()?)?;
            if item.count > 64 {
                return None;
            }
            patterns.push(item);
        }
        let filter_slots = SampleSlots::decode(saved.get("filterSlots"))?;
        if (block == "storagenetwork:process_kabel"
            && (patterns.len() > crate::PROCESS_GHOSTS || filter_slots.0 != 0))
            || !filter_slots.valid(patterns.len())
            || !process.valid_stage(&patterns, nbt, block == "storagenetwork:process_kabel")
        {
            return None;
        }
        let upgrade_slots = SampleSlots::decode(saved.get("upgradeSlots"))?;
        let mut upgrades = Vec::new();
        if let Some(value) = saved.get("upgrades") {
            let Value::List(entries) = value else {
                return None;
            };
            if entries.len() > CABLE_UPGRADE_SLOTS {
                return None;
            }
            for entry in entries {
                let item = match entry {
                    Value::String(id) => Stack::parse(&crate::indicator(id)?)?,
                    Value::Compound(raw) => Stack::parse(&fastnbt::to_bytes(raw).ok()?)?,
                    _ => return None,
                };
                Upgrade::from_item(&item.id)?;
                if item.count != u32::from(CABLE_UPGRADE_LIMIT)
                    || !matches!(item.key.get("components"), Some(Value::Compound(_)))
                {
                    return None;
                }
                upgrades.push(item);
            }
        }
        if !upgrade_slots.valid(upgrades.len()) {
            return None;
        }
        Some(Self {
            allowlist,
            nbt,
            priority,
            needs_redstone,
            operation,
            filter_slots,
            process,
            patterns,
            upgrade_slots,
            upgrades,
        })
    }

    fn encode(&self, root: &mut Compound) -> Option<()> {
        if self.patterns.len() > MAX_FILTERS
            || !self.filter_slots.valid(self.patterns.len())
            || self.upgrades.len() > CABLE_UPGRADE_SLOTS
            || !self.upgrade_slots.valid(self.upgrades.len())
            || self.process.outputs.len() > crate::PROCESS_GHOSTS
            || !self.process.valid_stage(&self.patterns, self.nbt, true)
        {
            return None;
        }
        let mut filters = Vec::new();
        for pattern in &self.patterns {
            let mut data = pattern.key.clone();
            data.insert(
                "count".into(),
                Value::Int(i32::try_from(pattern.count).ok()?),
            );
            filters.push(Value::Compound(data));
        }
        // Keep legacy ID lists for plain racks. NBT lists have one element
        // type, so a patched upgrade switches the whole rack to exact stacks.
        let plain = self.upgrades.iter().all(|item| {
            item.key.len() == 2
                && matches!(item.key.get("components"), Some(Value::Compound(c)) if c.is_empty())
        });
        let upgrades = self
            .upgrades
            .iter()
            .map(|item| {
                if plain {
                    Some(Value::String(item.id.clone()))
                } else {
                    fastnbt::from_bytes(&item.raw).ok()
                }
            })
            .collect::<Option<Vec<_>>>()?;
        let mut saved = Compound::from([
            ("allowlist".into(), Value::Byte(i8::from(self.allowlist))),
            ("nbt".into(), Value::Byte(i8::from(self.nbt))),
            ("priority".into(), Value::Int(self.priority)),
            (
                "needsRedstone".into(),
                Value::Byte(i8::from(self.needs_redstone)),
            ),
            ("patterns".into(), Value::List(filters)),
            ("upgrades".into(), Value::List(upgrades)),
        ]);
        self.upgrade_slots.save(&mut saved, "upgradeSlots");
        self.filter_slots.save(&mut saved, "filterSlots");
        let operation = &self.operation;
        if operation.item.is_some()
            || operation.limit != saved_fields::LIMIT_DEFAULT as u32
            || operation.comparison != Comparison::Less
        {
            let mut fields = Compound::from([(
                "compare".into(),
                Value::String(operation.comparison.id().into()),
            )]);
            saved_fields::set_limit(&mut fields, i32::try_from(operation.limit).ok()?);
            if let Some(stack) = &operation.item {
                let mut item = stack.key.clone();
                item.insert("count".into(), Value::Int(i32::try_from(stack.count).ok()?));
                fields.insert("item".into(), Value::Compound(item));
            } else {
                fields.insert("empty".into(), Value::Byte(1));
            }
            saved.insert(saved_fields::CHILD_KEY.into(), Value::Compound(fields));
        }
        let outputs = self
            .process
            .outputs
            .iter()
            .map(|stack| {
                let mut item = stack.key.clone();
                item.insert("count".into(), Value::Int(i32::try_from(stack.count).ok()?));
                Some(Value::Compound(item))
            })
            .collect::<Option<Vec<_>>>()?;
        let mut process = Compound::from([
            ("outputs".into(), Value::List(outputs)),
            (
                "phase".into(),
                Value::String(
                    match self.process.phase {
                        ProcessPhase::Exporting => "exporting",
                        ProcessPhase::Importing => "importing",
                    }
                    .into(),
                ),
            ),
            (
                "index".into(),
                Value::Int(i32::try_from(self.process.index).ok()?),
            ),
            (
                "progress".into(),
                Value::Int(i32::try_from(self.process.progress).ok()?),
            ),
            (
                "pending".into(),
                Value::Int(i32::try_from(self.process.pending).ok()?),
            ),
            (
                "always".into(),
                Value::Byte(i8::from(self.process.always_active)),
            ),
            (
                "inputFace".into(),
                Value::Byte(i8::try_from(self.process.input_face).ok()?),
            ),
            (
                "outputFace".into(),
                Value::Byte(i8::try_from(self.process.output_face).ok()?),
            ),
            (
                "craftingGrid".into(),
                Value::List(
                    self.process
                        .crafting_grid
                        .iter()
                        .map(|cell| {
                            cell.as_ref().map_or_else(
                                || {
                                    Value::Compound(Compound::from([(
                                        "empty".into(),
                                        Value::Byte(1),
                                    )]))
                                },
                                |item| {
                                    let mut tag = item.key.clone();
                                    tag.insert("count".into(), Value::Int(1));
                                    Value::Compound(tag)
                                },
                            )
                        })
                        .collect(),
                ),
            ),
            (
                "craftingCursor".into(),
                Value::Byte(i8::try_from(self.process.crafting_cursor).ok()?),
            ),
            (
                "craftingLoaded".into(),
                Value::Byte(i8::from(self.process.crafting_loaded)),
            ),
        ]);
        self.process.input_slots.save(&mut process, "inputSlots");
        self.process.output_slots.save(&mut process, "outputSlots");
        if let Some(escrow) = &self.process.escrow {
            let source = self.process.escrow_source.as_ref()?;
            let mut item = escrow.key.clone();
            item.insert(
                "count".into(),
                Value::Int(i32::try_from(escrow.count).ok()?),
            );
            process.insert("escrow".into(), Value::Compound(item));
            let mut origin = Compound::from([
                ("x".into(), Value::Int(source.position.x)),
                ("y".into(), Value::Int(source.position.y)),
                ("z".into(), Value::Int(source.position.z)),
                ("face".into(), Value::Byte(i8::try_from(source.face).ok()?)),
            ]);
            if let Some(dimension) = &source.dimension {
                origin.insert("dimension".into(), Value::String(dimension.clone()));
            }
            process.insert("escrowSource".into(), Value::Compound(origin));
        }
        saved.insert("process".into(), Value::Compound(process));
        root.insert(KEY.into(), Value::Compound(saved));
        Some(())
    }
}

/// Read all block entity data as a coherent host snapshot. An invalid saved filter disables
/// the attached inventory rather than silently widening permissions to every item type.
pub fn load(world: World<'_>, cable: Pos, block: &str) -> Option<Filter> {
    Some(load_snapshot(world, cable, block)?.0)
}

pub fn load_snapshot(
    world: World<'_>,
    cable: Pos,
    block: &str,
) -> Option<(Filter, EntitySnapshot)> {
    let Some(snapshot) = world.entity_snapshot(cable) else {
        moddedmc_api::info(&format!(
            "storagenetwork diagnostic: filter entity snapshot unavailable block={block} at {},{},{}",
            cable.x, cable.y, cable.z
        ));
        return None;
    };
    let filter = decode_snapshot_cached(world.id(), cable, block, &snapshot)?;
    Some((filter, snapshot))
}

pub fn decode_snapshot_cached(
    world_id: usize,
    cable: Pos,
    block: &str,
    snapshot: &EntitySnapshot,
) -> Option<Filter> {
    let key = (world_id, cable);
    if let Ok(cache) = FILTER_CACHE.lock()
        && let Some(entry) = cache.get(&key)
        && entry.incarnation == snapshot.incarnation
        && entry.block == block
        && entry.nbt == snapshot.nbt
    {
        return Some(entry.filter.clone());
    }
    let root: Compound = match fastnbt::from_bytes(&snapshot.nbt) {
        Ok(root) => root,
        Err(error) => {
            moddedmc_api::info(&format!(
                "storagenetwork diagnostic: filter NBT invalid block={block} at {},{},{}: {error}",
                cable.x, cable.y, cable.z
            ));
            return None;
        }
    };
    match Filter::decode(block, &root) {
        Some(filter) => {
            if let Ok(mut cache) = FILTER_CACHE.lock() {
                if cache.len() >= MAX_FILTER_CACHE && !cache.contains_key(&key) {
                    cache.clear();
                }
                cache.insert(
                    key,
                    CachedFilter {
                        block: block.to_owned(),
                        incarnation: snapshot.incarnation,
                        nbt: snapshot.nbt.clone(),
                        filter: filter.clone(),
                    },
                );
            }
            Some(filter)
        }
        None => {
            moddedmc_api::info(&format!(
                "storagenetwork diagnostic: filter state rejected block={block} at {},{},{}",
                cable.x, cable.y, cable.z
            ));
            None
        }
    }
}

/// Preserve every unrelated block-entity field, and compare snapshot/state/incarnation/NBT
/// atomically. A broken or replaced cable cannot receive an obsolete menu's filter writes.
pub fn update(
    world: World<'_>,
    cable: Pos,
    block: &str,
    change: impl FnOnce(&mut Filter) -> bool,
) -> bool {
    let Some(snapshot) = world.entity_snapshot(cable) else {
        return false;
    };
    let Ok(mut root) = fastnbt::from_bytes::<Compound>(&snapshot.nbt) else {
        return false;
    };
    let Some(mut filter) = Filter::decode(block, &root) else {
        return false;
    };
    if !change(&mut filter) || filter.encode(&mut root).is_none() {
        return false;
    }
    let Ok(new_nbt) = fastnbt::to_bytes(&root) else {
        return false;
    };
    let changed = world.compare_entity(cable, &snapshot, &new_nbt);
    if changed && block == "storagenetwork:drawer" {
        crate::drawer_front::mark(world, cable);
    }
    changed
}

/// Build a replacement block-entity image for one durable native-slot
/// transaction. The policy preimage must still match exactly; unrelated block
/// entity fields are copied from the same snapshot into the replacement.
pub fn transaction_replacement(
    snapshot: &moddedmc_api::content::EntitySnapshot,
    block: &str,
    expected: &Filter,
    replacement: &Filter,
) -> Option<Vec<u8>> {
    let mut root = fastnbt::from_bytes::<Compound>(&snapshot.nbt).ok()?;
    let current = Filter::decode(block, &root)?;
    let mut current_policy = Compound::new();
    current.encode(&mut current_policy)?;
    let mut expected_policy = Compound::new();
    expected.encode(&mut expected_policy)?;
    if current_policy != expected_policy {
        return None;
    }
    replacement.encode(&mut root)?;
    fastnbt::to_bytes(&root).ok()
}

#[test]
fn ordinary_processing_alternate_escrow_round_trips_paid_components_only()
-> Result<(), &'static str> {
    const BLOCK: &str = "storagenetwork:process_kabel";
    let stack = |id: &str, count: i32, marked: bool| -> Result<Stack, &'static str> {
        let tag = if marked {
            fastnbt::nbt!({"id": id, "count": count,
                "components": {"minecraft:custom_data": {"Actual": 784}}})
        } else {
            fastnbt::nbt!({"id": id, "count": count})
        };
        Stack::parse(&fastnbt::to_bytes(&tag).map_err(|_| "encode stack")?).ok_or("stack")
    };
    let mut filter = Filter::defaults(BLOCK);
    filter
        .patterns
        .push(stack("minecraft:iron_ingot", 2, false)?);
    filter
        .process
        .outputs
        .push(stack("minecraft:emerald", 2, false)?);
    let input = stack("minecraft:iron_ingot", 2, true)?;
    filter.process.escrow = Some(input.clone());
    filter.process.escrow_source = Some(EscrowSource {
        position: Pos { x: 1, y: 2, z: 3 },
        face: 3,
        dimension: None,
    });
    let mut root = Compound::new();
    filter.encode(&mut root).ok_or("alternate input stage")?;
    let decoded = Filter::decode(BLOCK, &root).ok_or("cold input")?;
    assert!(
        decoded
            .process
            .escrow
            .as_ref()
            .is_some_and(|item| { item.same_item(&input) && item.count == 2 })
    );
    assert!(Filter::decode("storagenetwork:import_kabel", &root).is_none());
    filter.nbt = true;
    assert!(filter.encode(&mut Compound::new()).is_none());
    filter.nbt = false;
    filter.process.escrow = Some(stack("minecraft:iron_ingot", 1, true)?);
    assert!(filter.encode(&mut Compound::new()).is_none()); // Not the complete remaining row.
    filter.process.escrow = Some(input);
    filter
        .process
        .escrow_source
        .as_mut()
        .ok_or("source")?
        .dimension = Some("minecraft:nether".into());
    assert!(filter.encode(&mut Compound::new()).is_none());
    // The existing exact remote stage remains valid under the NBT flag.
    let exact = filter.patterns.first().ok_or("exact sample")?.clone();
    filter.process.escrow = Some(exact.clone());
    filter.nbt = true;
    filter.encode(&mut root).ok_or("old exact foreign stage")?;
    let restored = Filter::decode(BLOCK, &root).ok_or("old exact foreign cold")?;
    assert!(
        restored
            .process
            .escrow
            .as_ref()
            .is_some_and(|item| { item.same_item(&exact) && item.count == 2 })
    );
    filter
        .process
        .escrow_source
        .as_mut()
        .ok_or("source")?
        .dimension = None;

    // A paid exact alternate output is independent of the input NBT flag.
    filter.nbt = true;
    filter.process.phase = ProcessPhase::Importing;
    filter.process.escrow_source.as_mut().ok_or("source")?.face = filter.process.output_face;
    let output = stack("minecraft:emerald", 2, true)?;
    filter.process.escrow = Some(output.clone());
    filter.encode(&mut root).ok_or("alternate output stage")?;
    let restored = Filter::decode(BLOCK, &root).ok_or("cold output")?;
    assert!(
        restored
            .process
            .escrow
            .as_ref()
            .is_some_and(|item| { item.same_item(&output) && item.count == 2 })
    );
    filter.process.progress = 1;
    let remainder = stack("minecraft:emerald", 1, true)?;
    filter.process.escrow = Some(remainder.clone());
    filter.encode(&mut root).ok_or("paid remainder")?;
    let restored = Filter::decode(BLOCK, &root).ok_or("cold remainder")?;
    assert!(
        restored
            .process
            .escrow
            .as_ref()
            .is_some_and(|item| { item.same_item(&remainder) && item.count == 1 })
    );
    // Cable removal may refund the paid remainder, never the ghost sample.
    let drops = Filter::contents(BLOCK, &fastnbt::to_bytes(&root).map_err(|_| "saved")?)
        .ok_or("paid drops")?;
    assert_eq!(drops.len(), 1);
    assert!(
        Stack::parse(drops.first().ok_or("paid drop")?)
            .is_some_and(|item| { item.same_item(&remainder) && item.count == 1 })
    );
    filter.process.escrow = Some(stack("minecraft:diamond", 1, true)?);
    assert!(filter.encode(&mut Compound::new()).is_none());
    Ok(())
}

#[test]
fn released_processing_filter_banks_preserve_native_sample_mask_width() {
    use crate::release_layouts::{PROCESS_INPUT_FILTER_SLOTS, PROCESS_OUTPUT_FILTER_SLOTS};

    assert_eq!(PROCESS_INPUT_FILTER_SLOTS, 9);
    assert_eq!(PROCESS_OUTPUT_FILTER_SLOTS, 9);
    assert_eq!(crate::PROCESS_GHOSTS, PROCESS_INPUT_FILTER_SLOTS);
    let top = 1 << (crate::PROCESS_GHOSTS - 1);
    assert!(SampleSlots::<{ crate::PROCESS_GHOSTS }>::decode(Some(&Value::Int(top))).is_some());
    assert!(
        SampleSlots::<{ crate::PROCESS_GHOSTS }>::decode(Some(&Value::Int(top << 1))).is_none()
    );
}

#[test]
fn upgrade_slots_preserve_legacy_contents_and_reject_overfull_stacks() {
    const BLOCK: &str = "storagenetwork:export_kabel";
    let saved = fastnbt::nbt!({
        "allowlist": 1i8, "nbt": 0i8, "patterns": [],
        "upgrades": ["storagenetwork:slow_upgrade"]
    });
    let mut root = Compound::from([(KEY.into(), saved)]);
    let mut rack = Filter::decode(BLOCK, &root).unwrap();
    assert_eq!(rack.interval(90), 180);
    let marked = fastnbt::nbt!({"id": "storagenetwork:speed_upgrade", "count": 4,
        "components": {"minecraft:custom_data": {"Marker": 47}}});
    let speed = Stack::parse(&fastnbt::to_bytes(&marked).unwrap()).unwrap();
    assert!(rack.install(Some(3), &speed));
    assert!(!rack.install(Some(3), &speed));
    rack.encode(&mut root).unwrap();
    let cable = Filter::decode(BLOCK, &root).unwrap();
    assert_eq!(cable.interval(30), 15);
    assert_eq!(cable.interval(90), 45);
    assert_eq!(cable.interval(1), 1);
    assert!(cable.upgrade(1).is_none());
    let drops = Filter::contents(BLOCK, &fastnbt::to_bytes(&root).unwrap()).unwrap();
    assert_eq!(drops.len(), 2);
    let dropped = Stack::parse(&drops[1]).unwrap();
    assert!(dropped.same_item(&speed) && dropped.count == 1);
    let Value::Compound(fields) = root.get_mut(KEY).unwrap() else {
        unreachable!()
    };
    fields.insert("upgradeSlots".into(), Value::Int(1));
    assert!(Filter::decode(BLOCK, &root).is_none());
    let Value::Compound(fields) = root.get_mut(KEY).unwrap() else {
        unreachable!()
    };
    fields.insert("upgrades".into(), Value::List(vec![marked]));
    assert!(Filter::decode(BLOCK, &root).is_none());
}

#[test]
fn cleared_operation_and_truncated_restriction_are_distinct() {
    const BLOCK: &str = "storagenetwork:import_filter_kabel";
    let load = |operation: Value| {
        let saved = fastnbt::nbt!({
            "allowlist": 0i8, "nbt": 0i8, "patterns": [],
            "upgrades": ["storagenetwork:operation_upgrade"], "operation": operation
        });
        Filter::decode(BLOCK, &Compound::from([(KEY.into(), saved)]))
    };
    let item = fastnbt::nbt!({"id":"minecraft:diamond","count":1});
    let mut cable =
        load(fastnbt::nbt!({"compare":"greater","limit":2,"item":item.clone()})).unwrap();
    assert!(!cable.operation_allows(2));
    assert!(cable.configure_operation(None));
    let mut root = Compound::new();
    cable.encode(&mut root).unwrap();
    let restored = Filter::decode(BLOCK, &root).unwrap();
    assert!(restored.operation_allows(2));
    assert_eq!(restored.operation.limit, 2);
    assert_eq!(restored.operation.comparison, Comparison::Greater);
    let Value::Compound(saved) = root.get(KEY).unwrap() else {
        unreachable!()
    };
    let Value::Compound(operation) = saved.get("operation").unwrap() else {
        unreachable!()
    };
    assert_eq!(operation.get("limit"), Some(&Value::Int(2)));
    assert!(load(fastnbt::nbt!({"compare":"greater","limit":2})).is_none());
    assert!(load(fastnbt::nbt!({"compare":"greater","limit":2,"item":item,"empty":1i8})).is_none());
    assert!(load(fastnbt::nbt!({"compare":"less","empty":1i8})).is_none());
    assert!(load(fastnbt::nbt!({"compare":"less","limit":2i8,"empty":1i8})).is_none());
    assert!(load(fastnbt::nbt!({"compare":"less","limit":-1,"empty":1i8})).is_none());

    // A physically absent operation keeps the old zero/default comparison;
    // a present well-typed zero with no item is also still omitted on save.
    let default = Filter::decode(BLOCK, &Compound::new()).unwrap();
    assert_eq!(default.operation.limit, 0);
    assert_eq!(default.operation.comparison, Comparison::Less);
    let zero = load(fastnbt::nbt!({"compare":"less","limit":0,"empty":1i8})).unwrap();
    let mut zero_root = Compound::new();
    zero.encode(&mut zero_root).unwrap();
    let Value::Compound(saved) = zero_root.get(KEY).unwrap() else {
        unreachable!()
    };
    assert!(!saved.contains_key("operation"));
    cable.operation.limit = i32::MAX as u32 + 1;
    assert!(cable.encode(&mut Compound::new()).is_none());
}
