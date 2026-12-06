//! Native persisted storage-link/import/export item filters. Java's default filter matches
//! the item type; the NBT toggle additionally requires equal components. Link and import
//! cables start as deny lists, while export cables start as empty allow lists.

use crate::stack::Stack;
use fastnbt::Value;
use moddedmc_api::{Pos, content::World};
use std::collections::HashMap;

type Compound = HashMap<String, Value>;
const KEY: &str = "storagenetwork_filter";
const MAX_FILTERS: usize = 18;
const MAX_UPGRADES: usize = 4;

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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Comparison {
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

#[derive(Clone, Debug)]
pub struct OperationRule {
    pub item: Stack,
    pub limit: u32,
    pub comparison: Comparison,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProcessPhase {
    Exporting,
    Importing,
}

#[derive(Clone, Debug)]
pub struct ProcessPlan {
    pub outputs: Vec<Stack>,
    pub phase: ProcessPhase,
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
    pub escrow_source: Option<(Pos, u8)>,
}

impl Default for ProcessPlan {
    fn default() -> Self {
        Self {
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
    pub fn valid_stage(&self, inputs: &[Stack]) -> bool {
        if self.input_face >= 6 || self.output_face >= 6 {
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
            || self.index != 0
            || self.progress != 0
        {
            return false;
        }
        if let Some(escrow) = &self.escrow {
            let Some((_, face)) = self.escrow_source else {
                return false;
            };
            let required = match self.phase {
                ProcessPhase::Exporting => inputs.get(self.index),
                ProcessPhase::Importing => self.outputs.get(self.index),
            };
            if face >= 6
                || self.crafting_grid.len() == 9
                || !required.is_some_and(|item| {
                    item.same_item(escrow)
                        && escrow.count > 0
                        && escrow.count <= item.count.saturating_sub(self.progress)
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
    /// Higher priority storage links receive the first transfer opportunity.
    pub priority: i32,
    /// The upstream connectable's needsRedstone flag. Unpowered ports pause only when set.
    pub needs_redstone: bool,
    /// Optional OP upgrade condition against the linked network's actual item count.
    pub operation: Option<OperationRule>,
    pub process: ProcessPlan,
    pub patterns: Vec<Stack>,
    pub upgrades: Vec<Upgrade>,
}

impl Filter {
    pub fn defaults(block: &str) -> Self {
        Self {
            allowlist: block == "storagenetwork:export_kabel",
            nbt: false,
            priority: 0,
            needs_redstone: false,
            operation: None,
            process: ProcessPlan::default(),
            patterns: Vec::new(),
            upgrades: Vec::new(),
        }
    }

    pub fn install(&mut self, upgrade: Upgrade) -> bool {
        if self.upgrades.len() == MAX_UPGRADES {
            return false;
        }
        self.upgrades.push(upgrade);
        true
    }

    /// Upstream priority: single overrides stack, speed overrides slow.
    pub fn transfer_rate(&self) -> u32 {
        if self.upgrades.contains(&Upgrade::Single) {
            1
        } else if self.upgrades.contains(&Upgrade::Stack) {
            64
        } else {
            4
        }
    }

    pub fn interval(&self) -> u64 {
        let speeds = self
            .upgrades
            .iter()
            .filter(|upgrade| **upgrade == Upgrade::Speed)
            .count();
        let slows = self
            .upgrades
            .iter()
            .filter(|upgrade| **upgrade == Upgrade::Slow)
            .count();
        if speeds > 0 {
            30 / (speeds as u64 + 1)
        } else {
            30 * (slows as u64 + 1)
        }
    }

    pub fn enabled(&self, powered: bool) -> bool {
        !self.needs_redstone || powered
    }

    pub fn has_upgrade(&self, upgrade: Upgrade) -> bool {
        self.upgrades.contains(&upgrade)
    }

    /// Stock upgrade target comes from the count of the matching ghost item. Upstream
    /// treats unconfigured items as a zero-item reserve for imports.
    pub fn stock_target(&self, candidate: &Stack) -> u32 {
        self.patterns
            .iter()
            .find(|pattern| self.matches(candidate, pattern))
            .map_or(0, |pattern| pattern.count)
    }

    pub fn configure_operation(&mut self, item: &Stack) -> bool {
        if !self.has_upgrade(Upgrade::Operation) {
            return false;
        }
        let Some(raw) = item.with_count(1) else {
            return false;
        };
        let Some(item) = Stack::parse(&raw) else {
            return false;
        };
        if self
            .operation
            .as_ref()
            .is_some_and(|existing| existing.item.same_item(&item))
        {
            return false;
        }
        self.operation = Some(OperationRule {
            item,
            limit: 0,
            comparison: Comparison::Less,
        });
        true
    }

    /// No configured comparison is the source's no-op OP upgrade behavior.
    pub fn operation_allows(&self, count: u64) -> bool {
        if !self.has_upgrade(Upgrade::Operation) {
            return true;
        }
        let Some(rule) = self.operation.as_ref() else {
            return true;
        };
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
        self.patterns.push(item.clone());
        true
    }

    pub fn remove(&mut self, item: &Stack) -> bool {
        let before = self.patterns.len();
        let nbt = self.nbt;
        self.patterns
            .retain(|pattern| !(pattern.id == item.id && (!nbt || pattern.same_item(item))));
        self.patterns.len() < before
    }

    fn decode(block: &str, root: &Compound) -> Option<Self> {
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
        let operation = match saved.get("operation") {
            None => None,
            Some(Value::Compound(fields)) => {
                let (Some(Value::Compound(raw)), Some(Value::Int(limit)), Some(Value::String(cmp))) = (
                    fields.get("item"),
                    fields.get("limit"),
                    fields.get("compare"),
                ) else {
                    return None;
                };
                let item = Stack::parse(&fastnbt::to_bytes(raw).ok()?)?;
                if item.count != 1 {
                    return None;
                }
                Some(OperationRule {
                    item,
                    limit: u32::try_from(*limit).ok()?,
                    comparison: Comparison::parse(cmp)?,
                })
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
                if outputs.len() > 9 {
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
                        (face < 6).then_some((
                            Pos {
                                x: *x,
                                y: *y,
                                z: *z,
                            },
                            face,
                        ))
                    }
                    _ => return None,
                };
                ProcessPlan {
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
        if (block == "storagenetwork:process_kabel" && patterns.len() > 9)
            || !process.valid_stage(&patterns)
        {
            return None;
        }
        let mut upgrades = Vec::new();
        if let Some(value) = saved.get("upgrades") {
            let Value::List(entries) = value else {
                return None;
            };
            if entries.len() > MAX_UPGRADES {
                return None;
            }
            for entry in entries {
                let Value::String(id) = entry else {
                    return None;
                };
                upgrades.push(Upgrade::from_item(id)?);
            }
        }
        Some(Self {
            allowlist,
            nbt,
            priority,
            needs_redstone,
            operation,
            process,
            patterns,
            upgrades,
        })
    }

    fn encode(&self, root: &mut Compound) -> Option<()> {
        if self.patterns.len() > MAX_FILTERS
            || self.upgrades.len() > MAX_UPGRADES
            || self.process.outputs.len() > 9
            || !self.process.valid_stage(&self.patterns)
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
        let mut saved = Compound::from([
            ("allowlist".into(), Value::Byte(i8::from(self.allowlist))),
            ("nbt".into(), Value::Byte(i8::from(self.nbt))),
            ("priority".into(), Value::Int(self.priority)),
            (
                "needsRedstone".into(),
                Value::Byte(i8::from(self.needs_redstone)),
            ),
            ("patterns".into(), Value::List(filters)),
            (
                "upgrades".into(),
                Value::List(
                    self.upgrades
                        .iter()
                        .map(|upgrade| Value::String(upgrade.id().into()))
                        .collect(),
                ),
            ),
        ]);
        if let Some(operation) = self.operation.as_ref() {
            let mut item = operation.item.key.clone();
            item.insert("count".into(), Value::Int(1));
            saved.insert(
                "operation".into(),
                Value::Compound(Compound::from([
                    ("item".into(), Value::Compound(item)),
                    (
                        "limit".into(),
                        Value::Int(i32::try_from(operation.limit).ok()?),
                    ),
                    (
                        "compare".into(),
                        Value::String(operation.comparison.id().into()),
                    ),
                ])),
            );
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
        if let Some(escrow) = &self.process.escrow {
            let (source, face) = self.process.escrow_source?;
            let mut item = escrow.key.clone();
            item.insert(
                "count".into(),
                Value::Int(i32::try_from(escrow.count).ok()?),
            );
            process.insert("escrow".into(), Value::Compound(item));
            process.insert(
                "escrowSource".into(),
                Value::Compound(Compound::from([
                    ("x".into(), Value::Int(source.x)),
                    ("y".into(), Value::Int(source.y)),
                    ("z".into(), Value::Int(source.z)),
                    ("face".into(), Value::Byte(i8::try_from(face).ok()?)),
                ])),
            );
        }
        saved.insert("process".into(), Value::Compound(process));
        root.insert(KEY.into(), Value::Compound(saved));
        Some(())
    }
}

/// Read all block entity data as a coherent host snapshot. An invalid saved filter disables
/// the attached inventory rather than silently widening permissions to every item type.
pub fn load(world: World<'_>, cable: Pos, block: &str) -> Option<Filter> {
    let Some(snapshot) = world.entity_snapshot(cable) else {
        moddedmc_api::info(&format!(
            "storagenetwork diagnostic: filter entity snapshot unavailable block={block} at {},{},{}",
            cable.x, cable.y, cable.z
        ));
        return None;
    };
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
        Some(filter) => Some(filter),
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
    world.compare_entity(cable, &snapshot, &new_nbt)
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

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(name: &str, count: i32, damage: i32) -> Stack {
        let raw = fastnbt::to_bytes(&Compound::from([
            ("id".into(), Value::String(name.into())),
            ("count".into(), Value::Int(count)),
            (
                "components".into(),
                Value::Compound(Compound::from([(
                    "minecraft:damage".into(),
                    Value::Int(damage),
                )])),
            ),
        ]))
        .unwrap();
        Stack::parse(&raw).unwrap()
    }

    #[test]
    fn export_empty_allowlist_never_drains_storage() {
        let export = Filter::defaults("storagenetwork:export_kabel");
        let item = sample("minecraft:iron_ingot", 5, 0);
        assert!(!export.allows(&item));
        assert!(Filter::defaults("storagenetwork:filter_kabel").allows(&item));
    }

    #[test]
    fn items_only_match_components_when_nbt_switch_is_on() {
        let iron = sample("minecraft:iron_sword", 1, 1);
        let damaged = sample("minecraft:iron_sword", 5, 9);
        let other = sample("minecraft:golden_sword", 1, 1);
        let mut filter = Filter::defaults("storagenetwork:export_kabel");
        assert!(filter.add(&iron));
        assert!(filter.allows(&damaged));
        assert!(!filter.allows(&other));
        filter.nbt = true;
        assert!(!filter.allows(&damaged));
        assert!(filter.allows(&iron));
        assert!(filter.add(&damaged));
        assert!(filter.remove(&damaged));
        assert!(filter.allows(&iron));
    }

    #[test]
    fn filters_round_trip_without_rewriting_unrelated_block_nbt() {
        let mut original = Compound::from([
            ("id".into(), Value::String("minecraft:barrel".into())),
            ("foreign_field".into(), Value::Int(12345)),
        ]);
        let item = sample("minecraft:diamond", 1, 0);
        let mut policy = Filter::defaults("storagenetwork:export_kabel");
        assert!(policy.add(&item));
        policy.encode(&mut original).unwrap();
        let encoded = fastnbt::to_bytes(&original).unwrap();
        let decoded: Compound = fastnbt::from_bytes(&encoded).unwrap();
        assert_eq!(decoded.get("foreign_field"), Some(&Value::Int(12345)));
        let restored = Filter::decode("storagenetwork:export_kabel", &decoded).unwrap();
        assert_eq!(restored.patterns.len(), 1);
        assert!(restored.allows(&item));
    }

    #[test]
    fn corrupt_policy_fails_closed() {
        let mut root = Compound::new();
        root.insert(
            KEY.into(),
            Value::Compound(Compound::from([
                ("allowlist".into(), Value::Byte(1)),
                ("nbt".into(), Value::Byte(0)),
                ("patterns".into(), Value::List(vec![Value::Int(123)])),
            ])),
        );
        assert!(Filter::decode("storagenetwork:filter_kabel", &root).is_none());
    }

    #[test]
    fn upgrade_rates_match_java_priority_and_four_individual_slots() {
        let mut policy = Filter::defaults("storagenetwork:import_kabel");
        assert_eq!((policy.interval(), policy.transfer_rate()), (30, 4));
        assert!(policy.install(Upgrade::Slow));
        assert_eq!(policy.interval(), 60);
        assert!(policy.install(Upgrade::Speed));
        assert_eq!(policy.interval(), 15);
        assert!(policy.install(Upgrade::Stack));
        assert_eq!(policy.transfer_rate(), 64);
        assert!(policy.install(Upgrade::Single));
        assert_eq!(policy.transfer_rate(), 1);
        assert!(!policy.install(Upgrade::Speed));
    }

    #[test]
    fn installed_upgrades_round_trip_as_source_item_ids() {
        let mut policy = Filter::defaults("storagenetwork:export_kabel");
        assert!(policy.install(Upgrade::Speed));
        assert!(policy.install(Upgrade::Stack));
        assert!(policy.install(Upgrade::Chunkload));
        let mut nbt = Compound::new();
        policy.encode(&mut nbt).unwrap();
        let copied: Compound = fastnbt::from_bytes(&fastnbt::to_bytes(&nbt).unwrap()).unwrap();
        let decoded = Filter::decode("storagenetwork:export_kabel", &copied).unwrap();
        assert_eq!(
            decoded.upgrades,
            vec![Upgrade::Speed, Upgrade::Stack, Upgrade::Chunkload]
        );
        assert_eq!(decoded.interval(), 15);
        assert_eq!(decoded.transfer_rate(), 64);
    }

    #[test]
    fn redstone_control_is_opt_in_and_preserved_through_restart() {
        let mut port = Filter::defaults("storagenetwork:export_kabel");
        assert!(port.enabled(false));
        port.needs_redstone = true;
        assert!(!port.enabled(false));
        assert!(port.enabled(true));
        let mut nbt = Compound::new();
        port.encode(&mut nbt).unwrap();
        let roundtrip: Compound = fastnbt::from_bytes(&fastnbt::to_bytes(&nbt).unwrap()).unwrap();
        let restored = Filter::decode("storagenetwork:export_kabel", &roundtrip).unwrap();
        assert!(restored.needs_redstone);
        assert!(!restored.enabled(false));

        // A previously saved cable must retain the always-on behavior.
        let mut legacy = roundtrip.clone();
        if let Some(Value::Compound(stored)) = legacy.get_mut(KEY) {
            stored.remove("needsRedstone");
        }
        assert!(
            Filter::decode("storagenetwork:export_kabel", &legacy)
                .unwrap()
                .enabled(false)
        );
        if let Some(Value::Compound(stored)) = legacy.get_mut(KEY) {
            stored.insert("needsRedstone".into(), Value::String("malformed".into()));
        }
        assert!(Filter::decode("storagenetwork:export_kabel", &legacy).is_none());
    }

    #[test]
    fn stock_target_counts_and_extra_filter_slots_survive_serialization() {
        let mut policy = Filter::defaults("storagenetwork:export_kabel");
        for i in 0..18 {
            let pattern = sample(&format!("test:item_{i}"), i + 1, 0);
            assert!(policy.add(&pattern));
        }
        assert!(!policy.add(&sample("test:too_many", 1, 0)));
        let mut nbt = Compound::new();
        policy.encode(&mut nbt).unwrap();
        let decoded = Filter::decode("storagenetwork:export_kabel", &nbt).unwrap();
        assert_eq!(decoded.patterns.len(), 18);
        assert_eq!(decoded.patterns[17].count, 18);
    }

    #[test]
    fn operation_comparison_requires_installed_upgrade_and_persists_exact_item() {
        let match_item = sample("minecraft:diamond", 40, 0);
        let other_item = sample("minecraft:iron_ingot", 1, 0);
        let mut policy = Filter::defaults("storagenetwork:export_kabel");
        assert!(!policy.configure_operation(&match_item));
        assert!(policy.operation_allows(8));
        assert!(policy.install(Upgrade::Operation));
        assert!(policy.configure_operation(&match_item));
        assert!(!policy.configure_operation(&match_item));
        assert_eq!(policy.operation.as_ref().unwrap().item.count, 1);
        assert!(policy.configure_operation(&other_item));
        assert!(policy.configure_operation(&match_item));
        let rule = policy.operation.as_mut().unwrap();
        rule.limit = 40;
        assert_eq!(rule.comparison, Comparison::Less);
        assert!(policy.operation_allows(39));
        assert!(!policy.operation_allows(40));
        policy.operation.as_mut().unwrap().comparison = Comparison::Equal;
        assert!(!policy.operation_allows(39));
        assert!(policy.operation_allows(40));
        policy.operation.as_mut().unwrap().comparison = Comparison::Greater;
        assert!(!policy.operation_allows(40));
        assert!(policy.operation_allows(41));

        let mut root = Compound::new();
        policy.encode(&mut root).unwrap();
        let decoded: Compound = fastnbt::from_bytes(&fastnbt::to_bytes(&root).unwrap()).unwrap();
        let mut restored = Filter::decode("storagenetwork:export_kabel", &decoded).unwrap();
        assert_eq!(restored.operation.as_ref().unwrap().limit, 40);
        assert_eq!(
            restored.operation.as_ref().unwrap().comparison,
            Comparison::Greater
        );
        assert!(
            restored
                .operation
                .as_ref()
                .unwrap()
                .item
                .same_item(&match_item)
        );
        assert!(restored.operation_allows(41));
        restored.upgrades.clear();
        assert!(restored.operation_allows(0));
        assert_eq!(Comparison::Greater.next(), Comparison::Less);

        let mut corrupted = decoded;
        let Some(Value::Compound(saved)) = corrupted.get_mut(KEY) else {
            unreachable!();
        };
        if let Some(Value::Compound(op)) = saved.get_mut("operation") {
            op.insert("limit".into(), Value::Int(-1));
        }
        assert!(Filter::decode("storagenetwork:export_kabel", &corrupted).is_none());
    }

    #[test]
    fn priority_roundtrips_negative_values_and_defaults_for_older_worlds() {
        let mut policy = Filter::defaults("storagenetwork:storage_kabel");
        policy.priority = -64;
        let mut root = Compound::new();
        policy.encode(&mut root).unwrap();
        let restored = Filter::decode("storagenetwork:storage_kabel", &root).unwrap();
        assert_eq!(restored.priority, -64);
        let Some(Value::Compound(saved)) = root.get_mut(KEY) else {
            unreachable!()
        };
        saved.remove("priority");
        assert_eq!(
            Filter::decode("storagenetwork:storage_kabel", &root)
                .unwrap()
                .priority,
            0
        );
    }

    #[test]
    fn processing_recipe_queue_and_machine_sides_survive_restart() {
        let mut process = Filter::defaults("storagenetwork:process_kabel");
        assert!(process.add(&sample("minecraft:iron_ore", 2, 0)));
        process
            .process
            .outputs
            .push(sample("minecraft:iron_ingot", 2, 0));
        assert!(!process.process.active());
        process.process.pending = 2;
        process.process.input_face = 4;
        process.process.output_face = 5;
        assert!(process.process.active());
        let mut root = Compound::new();
        process.encode(&mut root).unwrap();
        let encoded = fastnbt::to_bytes(&root).unwrap();
        let restored_root: Compound = fastnbt::from_bytes(&encoded).unwrap();
        let mut restored = Filter::decode("storagenetwork:process_kabel", &restored_root).unwrap();
        assert_eq!(restored.process.pending, 2);
        assert_eq!(restored.process.input_face, 4);
        assert_eq!(restored.process.output_face, 5);
        assert_eq!(restored.patterns[0].count, 2);
        assert_eq!(restored.process.outputs[0].count, 2);
        assert_eq!(restored.process.phase, ProcessPhase::Exporting);
        restored.process.advanced(restored.patterns.len(), 2, 2);
        assert_eq!(restored.process.phase, ProcessPhase::Importing);
        assert_eq!(restored.process.pending, 2);
        restored.process.advanced(restored.patterns.len(), 2, 2);
        assert_eq!(restored.process.phase, ProcessPhase::Exporting);
        assert_eq!(restored.process.pending, 1);
        restored.process.advanced(restored.patterns.len(), 2, 2);
        restored.process.advanced(restored.patterns.len(), 2, 2);
        assert!(!restored.process.active());

        // A malformed saved machine side or stage must never select an
        // arbitrary handler and move items from an unintended machine face.
        let mut bad = restored_root;
        {
            let Some(Value::Compound(policy)) = bad.get_mut(KEY) else {
                unreachable!();
            };
            let Some(Value::Compound(plan)) = policy.get_mut("process") else {
                unreachable!();
            };
            plan.insert("outputFace".into(), Value::Byte(11));
        }
        assert!(Filter::decode("storagenetwork:process_kabel", &bad).is_none());
        {
            let Some(Value::Compound(policy)) = bad.get_mut(KEY) else {
                unreachable!();
            };
            let Some(Value::Compound(plan)) = policy.get_mut("process") else {
                unreachable!();
            };
            plan.insert("outputFace".into(), Value::Byte(0));
            plan.insert("phase".into(), Value::String("malformed".into()));
        }
        assert!(Filter::decode("storagenetwork:process_kabel", &bad).is_none());
    }

    #[test]
    fn pending_processing_may_be_edited_only_before_first_real_transfer() {
        let mut policy = Filter::defaults("storagenetwork:process_kabel");
        policy.patterns.push(sample("minecraft:iron_ore", 3, 0));
        policy
            .process
            .outputs
            .push(sample("minecraft:iron_ingot", 3, 0));
        policy.process.pending = 1;
        assert!(policy.process.can_reconfigure());

        policy.process.advanced(policy.patterns.len(), 3, 1);
        assert!(!policy.process.can_reconfigure());
        let mut serialized = Compound::new();
        policy.encode(&mut serialized).unwrap();
        let resumed = Filter::decode("storagenetwork:process_kabel", &serialized).unwrap();
        assert_eq!(resumed.process.progress, 1);
        assert!(!resumed.process.can_reconfigure());

        policy.process.advanced(policy.patterns.len(), 3, 2);
        assert_eq!(policy.process.phase, ProcessPhase::Importing);
        assert_eq!(policy.process.progress, 0);
        assert!(!policy.process.can_reconfigure());
        policy.process.advanced(policy.patterns.len(), 3, 3);
        assert!(policy.process.can_reconfigure());
    }

    #[test]
    fn disabling_continuous_mode_finishes_an_inflight_machine_job() {
        let mut plan = ProcessPlan {
            always_active: true,
            ..ProcessPlan::default()
        };
        plan.advanced(1, 2, 1);
        assert!(!plan.can_reconfigure());
        plan.toggle_always_active();
        assert!(!plan.always_active);
        assert_eq!(plan.pending, 1);
        assert!(plan.active());
        plan.advanced(1, 2, 1);
        assert_eq!(plan.phase, ProcessPhase::Importing);
        plan.advanced(1, 2, 2);
        assert_eq!(plan.pending, 0);
        assert!(!plan.active());
        assert!(plan.can_reconfigure());
    }

    #[test]
    fn reactivating_continuous_mode_does_not_replay_the_stop_reservation() {
        let mut plan = ProcessPlan {
            always_active: true,
            ..ProcessPlan::default()
        };
        plan.advanced(1, 1, 1);
        plan.toggle_always_active();
        assert_eq!(plan.pending, 1);
        plan.toggle_always_active();
        assert!(plan.always_active);
        plan.advanced(1, 1, 1);
        assert_eq!(plan.pending, 0);
        plan.toggle_always_active();
        assert!(!plan.active());
    }

    #[test]
    fn process_checkpoint_roundtrip_preserves_a_partial_second_input() {
        let mut cable = Filter::defaults("storagenetwork:process_kabel");
        cable.patterns.push(sample("minecraft:iron_ore", 2, 0));
        cable.patterns.push(sample("minecraft:gold_ore", 3, 0));
        cable
            .process
            .outputs
            .push(sample("minecraft:gold_ingot", 1, 0));
        cable.process.pending = 1;
        cable.process.advanced(2, 2, 2);
        assert_eq!(cable.process.index, 1);
        cable.process.advanced(2, 3, 1);
        assert_eq!(cable.process.progress, 1);
        assert!(cable.process.valid_stage(&cable.patterns));
        let mut block_entity = Compound::new();
        cable.encode(&mut block_entity).unwrap();
        let restored: Compound =
            fastnbt::from_bytes(&fastnbt::to_bytes(&block_entity).unwrap()).unwrap();
        let resumed = Filter::decode("storagenetwork:process_kabel", &restored).unwrap();
        assert_eq!(resumed.process.phase, ProcessPhase::Exporting);
        assert_eq!(resumed.process.index, 1);
        assert_eq!(resumed.process.progress, 1);
        assert!(!resumed.process.can_reconfigure());
    }

    #[test]
    fn durable_process_escrow_roundtrips_and_is_bound_to_the_active_stage() {
        let mut cable = Filter::defaults("storagenetwork:process_kabel");
        cable.patterns.push(sample("minecraft:iron_ore", 3, 0));
        cable
            .process
            .outputs
            .push(sample("minecraft:iron_ingot", 2, 0));
        cable.process.pending = 1;
        cable.process.escrow = Some(sample("minecraft:iron_ore", 2, 0));
        cable.process.escrow_source = Some((Pos { x: 3, y: 64, z: 5 }, 2));
        let mut root = Compound::new();
        cable.encode(&mut root).unwrap();
        let restored = Filter::decode("storagenetwork:process_kabel", &root).unwrap();
        assert_eq!(restored.process.escrow.as_ref().unwrap().count, 2);
        assert!(!restored.process.can_reconfigure());

        let Some(Value::Compound(saved)) = root.get_mut(KEY) else {
            panic!("encoded filter is missing");
        };
        let Some(Value::Compound(process)) = saved.get_mut("process") else {
            panic!("encoded process is missing");
        };
        let mut wrong_item = sample("minecraft:diamond", 1, 0).key.clone();
        wrong_item.insert("count".into(), Value::Int(1));
        process.insert("escrow".into(), Value::Compound(wrong_item));
        assert!(
            Filter::decode("storagenetwork:process_kabel", &root).is_none(),
            "escrow must match the exact current stage item"
        );
    }

    #[test]
    fn transaction_replacement_preserves_unrelated_entity_fields_and_rejects_stale_policy() {
        let expected = Filter::defaults("storagenetwork:import_kabel");
        let mut replacement = expected.clone();
        replacement.needs_redstone = true;
        let mut root = Compound::from([("foreign".into(), Value::String("preserved".into()))]);
        expected.encode(&mut root).unwrap();
        let snapshot = moddedmc_api::content::EntitySnapshot {
            state: 7,
            incarnation: 11,
            nbt: fastnbt::to_bytes(&root).unwrap(),
        };

        let bytes = transaction_replacement(
            &snapshot,
            "storagenetwork:import_kabel",
            &expected,
            &replacement,
        )
        .unwrap();
        let updated = fastnbt::from_bytes::<Compound>(&bytes).unwrap();
        assert_eq!(
            updated.get("foreign"),
            Some(&Value::String("preserved".into()))
        );
        assert!(
            Filter::decode("storagenetwork:import_kabel", &updated)
                .unwrap()
                .needs_redstone
        );

        let mut changed = expected.clone();
        changed.needs_redstone = true;
        let mut stale_root =
            Compound::from([("foreign".into(), Value::String("preserved".into()))]);
        changed.encode(&mut stale_root).unwrap();
        let stale_snapshot = moddedmc_api::content::EntitySnapshot {
            state: snapshot.state,
            incarnation: snapshot.incarnation + 1,
            nbt: fastnbt::to_bytes(&stale_root).unwrap(),
        };
        assert!(
            transaction_replacement(
                &stale_snapshot,
                "storagenetwork:import_kabel",
                &expected,
                &replacement,
            )
            .is_none(),
            "a slot transaction must not overwrite a newer cable policy"
        );
    }

    #[test]
    fn malformed_processing_stage_fails_closed_before_touching_machine_items() {
        let mut cable = Filter::defaults("storagenetwork:process_kabel");
        cable.patterns.push(sample("minecraft:iron_ore", 2, 0));
        cable
            .process
            .outputs
            .push(sample("minecraft:iron_ingot", 1, 0));
        cable.process.pending = 1;
        let mut clean = Compound::new();
        cable.encode(&mut clean).unwrap();
        let edit_process = |change: &mut dyn FnMut(&mut Compound)| {
            let mut corrupted = clean.clone();
            let Some(Value::Compound(policy)) = corrupted.get_mut(KEY) else {
                unreachable!()
            };
            let Some(Value::Compound(process)) = policy.get_mut("process") else {
                unreachable!()
            };
            change(process);
            assert!(
                Filter::decode("storagenetwork:process_kabel", &corrupted).is_none(),
                "invalid process checkpoint must not resume"
            );
        };
        edit_process(&mut |process| {
            process.insert("index".into(), Value::Int(1));
        });
        edit_process(&mut |process| {
            process.insert("progress".into(), Value::Int(2));
        });
        edit_process(&mut |process| {
            process.insert("phase".into(), Value::String("importing".into()));
            process.insert("progress".into(), Value::Int(1));
        });
        edit_process(&mut |process| {
            process.insert("inputFace".into(), Value::Byte(-1));
        });
        let mut empty_inputs = clean.clone();
        let Some(Value::Compound(policy)) = empty_inputs.get_mut(KEY) else {
            unreachable!()
        };
        let Some(Value::List(patterns)) = policy.get_mut("patterns") else {
            unreachable!()
        };
        patterns.clear();
        if let Some(Value::Compound(process)) = policy.get_mut("process") {
            process.insert("phase".into(), Value::String("importing".into()));
        }
        assert!(Filter::decode("storagenetwork:process_kabel", &empty_inputs).is_none());
    }

    #[test]
    fn invalid_in_memory_stage_cannot_be_written_as_a_new_checkpoint() {
        let mut cable = Filter::defaults("storagenetwork:process_kabel");
        cable.patterns.push(sample("minecraft:iron_ore", 4, 0));
        cable
            .process
            .outputs
            .push(sample("minecraft:iron_ingot", 1, 0));
        cable.process.index = 2;
        assert!(cable.encode(&mut Compound::new()).is_none());
        cable.process.index = 0;
        cable.process.progress = 4;
        assert!(cable.encode(&mut Compound::new()).is_none());
        cable.process.progress = 3;
        assert!(cable.encode(&mut Compound::new()).is_some());
    }

    #[test]
    fn invalid_saved_boolean_flags_never_change_filter_permissions() {
        let mut policy = Filter::defaults("storagenetwork:export_kabel");
        policy.patterns.push(sample("minecraft:diamond", 1, 0));
        let mut base = Compound::new();
        policy.encode(&mut base).unwrap();
        assert!(Filter::decode("storagenetwork:export_kabel", &base).is_some());

        for (field, bad) in [
            ("allowlist", Value::Byte(2)),
            ("allowlist", Value::Byte(-1)),
            ("nbt", Value::Byte(5)),
            ("needsRedstone", Value::Byte(3)),
        ] {
            let mut corrupted = base.clone();
            let Some(Value::Compound(saved)) = corrupted.get_mut(KEY) else {
                unreachable!()
            };
            saved.insert(field.into(), bad);
            assert!(
                Filter::decode("storagenetwork:export_kabel", &corrupted).is_none(),
                "malformed {field} must not enable a different storage policy"
            );
        }
        let mut malformed_process = base.clone();
        let Some(Value::Compound(saved)) = malformed_process.get_mut(KEY) else {
            unreachable!()
        };
        let Some(Value::Compound(process)) = saved.get_mut("process") else {
            unreachable!()
        };
        process.insert("always".into(), Value::Byte(-1));
        assert!(Filter::decode("storagenetwork:export_kabel", &malformed_process).is_none());
    }

    #[test]
    fn three_by_three_crafting_pattern_roundtrips_holes_and_cursor() {
        let mut cable = Filter::defaults("storagenetwork:process_kabel");
        cable.process.crafting_grid = vec![None; 9];
        cable.process.crafting_grid[0] = Some(sample("minecraft:oak_planks", 1, 0));
        cable.process.crafting_grid[4] = Some(sample("minecraft:stick", 1, 0));
        cable.process.crafting_grid[8] = Some(sample("minecraft:oak_planks", 1, 0));
        cable.process.crafting_cursor = 6;
        let mut block_entity = Compound::new();
        cable.encode(&mut block_entity).unwrap();

        let restored: Compound =
            fastnbt::from_bytes(&fastnbt::to_bytes(&block_entity).unwrap()).unwrap();
        let resumed = Filter::decode("storagenetwork:process_kabel", &restored).unwrap();
        assert_eq!(resumed.process.crafting_grid.len(), 9);
        assert_eq!(
            resumed.process.crafting_grid[0].as_ref().unwrap().id,
            "minecraft:oak_planks"
        );
        assert!(resumed.process.crafting_grid[1].is_none());
        assert_eq!(
            resumed.process.crafting_grid[4].as_ref().unwrap().id,
            "minecraft:stick"
        );
        assert_eq!(
            resumed.process.crafting_grid[8].as_ref().unwrap().id,
            "minecraft:oak_planks"
        );
        assert_eq!(resumed.process.crafting_cursor, 6);
        assert!(resumed.process.can_reconfigure());

        cable.process.crafting_loaded = true;
        cable.process.pending = 1;
        cable.encode(&mut block_entity).unwrap();
        let restored: Compound =
            fastnbt::from_bytes(&fastnbt::to_bytes(&block_entity).unwrap()).unwrap();
        let in_flight = Filter::decode("storagenetwork:process_kabel", &restored).unwrap();
        assert!(in_flight.process.crafting_loaded);
        assert!(!in_flight.process.can_reconfigure());
    }

    #[test]
    fn malformed_crafting_patterns_and_loaded_empty_grids_fail_closed() {
        let mut cable = Filter::defaults("storagenetwork:process_kabel");
        cable.process.crafting_grid = vec![None; 9];
        cable.process.crafting_grid[0] = Some(sample("minecraft:diamond", 1, 0));
        let mut base = Compound::new();
        cable.encode(&mut base).unwrap();
        let empty_cell = || Value::Compound(Compound::from([("empty".into(), Value::Byte(1))]));

        let corrupt = |edit: &mut dyn FnMut(&mut Compound)| {
            let mut value = base.clone();
            let Some(Value::Compound(policy)) = value.get_mut(KEY) else {
                unreachable!()
            };
            let Some(Value::Compound(process)) = policy.get_mut("process") else {
                unreachable!()
            };
            edit(process);
            assert!(Filter::decode("storagenetwork:process_kabel", &value).is_none());
        };
        corrupt(&mut |process| {
            process.insert("craftingCursor".into(), Value::Byte(10));
        });
        corrupt(&mut |process| {
            process.insert(
                "craftingGrid".into(),
                Value::List((0..8).map(|_| empty_cell()).collect()),
            );
        });
        corrupt(&mut |process| {
            let Some(Value::List(grid)) = process.get_mut("craftingGrid") else {
                unreachable!()
            };
            let mut item = sample("minecraft:diamond", 2, 0).key;
            item.insert("count".into(), Value::Int(2));
            grid[0] = Value::Compound(item);
        });
        corrupt(&mut |process| {
            process.insert("craftingLoaded".into(), Value::Byte(1));
            process.insert(
                "craftingGrid".into(),
                Value::List((0..9).map(|_| empty_cell()).collect()),
            );
        });
    }

    #[test]
    fn crafter_pattern_stays_locked_until_the_machine_grid_is_cleared() {
        let mut plan = ProcessPlan {
            crafting_grid: vec![None; 9],
            pending: 1,
            ..ProcessPlan::default()
        };
        plan.crafting_grid[0] = Some(sample("minecraft:iron_ingot", 1, 0));
        assert!(!plan.can_reconfigure(), "a queued pattern cannot be edited");
        plan.pending = 0;
        assert!(plan.can_reconfigure());
        plan.crafting_loaded = true;
        assert!(
            !plan.can_reconfigure(),
            "items in the Crafter lock the pattern"
        );
        plan.always_active = true;
        plan.toggle_always_active();
        assert_eq!(
            plan.pending, 1,
            "turning auto off must finish the in-flight grid"
        );
        plan.crafting_loaded = false;
        plan.pending = 0;
        assert!(!plan.always_active);
        assert!(!plan.active());
        assert!(plan.can_reconfigure());
    }
}
