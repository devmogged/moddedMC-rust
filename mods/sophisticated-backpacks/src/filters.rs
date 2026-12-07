//! Filter policy traced to SophisticatedCore FilterLogic, ContentsFilterLogic,
//! FilterUpgradeWrapper and FilteredItemHandler in the pinned release.
use super::{Stack, Value, custom_data, item_id, single_item_id, stack_fields};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::OnceLock;

const KEY: &str = "moddedmc:backpack_filter";

#[derive(Clone, Copy, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct FilterSlotConfig {
    filter_slots: usize,
    advanced_filter_slots: usize,
    slots_in_row: usize,
    advanced_slots_in_row: usize,
}

impl Default for FilterSlotConfig {
    fn default() -> Self {
        Self {
            filter_slots: 9,
            advanced_filter_slots: 16,
            slots_in_row: 3,
            advanced_slots_in_row: 4,
        }
    }
}

impl FilterSlotConfig {
    // Core FilteredUpgradeConfigBase.java:11; Backpacks Config.java:169–176.
    fn valid(&self) -> bool {
        (1..=20).contains(&self.filter_slots)
            && (1..=20).contains(&self.advanced_filter_slots)
            && (1..=6).contains(&self.slots_in_row)
            && (1..=6).contains(&self.advanced_slots_in_row)
    }

    fn slots(&self, advanced: bool) -> usize {
        if advanced {
            self.advanced_filter_slots
        } else {
            self.filter_slots
        }
    }

    fn row_width(self, advanced: bool) -> usize {
        if advanced {
            self.advanced_slots_in_row
        } else {
            self.slots_in_row
        }
    }
}

static IO_CONFIG: OnceLock<FilterSlotConfig> = OnceLock::new();
static PICKUP_CONFIG: OnceLock<FilterSlotConfig> = OnceLock::new();
static FEEDING_CONFIG: OnceLock<FilterSlotConfig> = OnceLock::new();
static DEPOSIT_CONFIG: OnceLock<FilterSlotConfig> = OnceLock::new();
static RESTOCK_CONFIG: OnceLock<FilterSlotConfig> = OnceLock::new();
static COMPACTING_CONFIG: OnceLock<FilterSlotConfig> = OnceLock::new();
static VOID_CONFIG: OnceLock<VoidConfig> = OnceLock::new();
static REFILL_CONFIG: OnceLock<RefillConfig> = OnceLock::new();
static TOOL_SWAPPER_CONFIG: OnceLock<ToolSwapperConfig> = OnceLock::new();
static ALCHEMY_CONFIG: OnceLock<AlchemyConfig> = OnceLock::new();

#[derive(Clone, Copy, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct AlchemyConfig {
    filter_slots: usize,
    advanced_filter_slots: usize,
}

impl Default for AlchemyConfig {
    fn default() -> Self {
        Self {
            filter_slots: 4,
            advanced_filter_slots: 8,
        }
    }
}

#[derive(Clone, Copy, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct RefillConfig {
    filter_slots: usize,
    advanced_filter_slots: usize,
    slots_in_row: usize,
    advanced_slots_in_row: usize,
}

impl Default for RefillConfig {
    fn default() -> Self {
        Self {
            filter_slots: 6,
            advanced_filter_slots: 12,
            slots_in_row: 3,
            advanced_slots_in_row: 4,
        }
    }
}

impl RefillConfig {
    fn slots(self) -> FilterSlotConfig {
        FilterSlotConfig {
            filter_slots: self.filter_slots,
            advanced_filter_slots: self.advanced_filter_slots,
            slots_in_row: self.slots_in_row,
            advanced_slots_in_row: self.advanced_slots_in_row,
        }
    }
}

#[derive(Clone, Copy, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct ToolSwapperConfig {
    filter_slots: usize,
    slots_in_row: usize,
}

impl Default for ToolSwapperConfig {
    fn default() -> Self {
        Self {
            filter_slots: 8,
            slots_in_row: 4,
        }
    }
}

#[derive(Clone, Copy, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct VoidConfig {
    #[serde(flatten)]
    slots: FilterSlotConfig,
    void_always_enabled: bool,
    advanced_void_always_enabled: bool,
}

impl Default for VoidConfig {
    fn default() -> Self {
        Self {
            slots: FilterSlotConfig::default(),
            void_always_enabled: true,
            advanced_void_always_enabled: true,
        }
    }
}

impl VoidConfig {
    fn always_enabled(self, advanced: bool) -> bool {
        if advanced {
            self.advanced_void_always_enabled
        } else {
            self.void_always_enabled
        }
    }
}

pub(super) fn configure() {
    IO_CONFIG.get_or_init(|| load_slot_config("filter.json"));
    PICKUP_CONFIG.get_or_init(|| load_slot_config("pickup.json"));
    FEEDING_CONFIG.get_or_init(|| load_slot_config("feeding.json"));
    DEPOSIT_CONFIG.get_or_init(|| load_slot_config("deposit.json"));
    RESTOCK_CONFIG.get_or_init(|| load_slot_config("restock.json"));
    COMPACTING_CONFIG.get_or_init(|| load_slot_config("compacting.json"));
    VOID_CONFIG.get_or_init(|| load_config("void.json", |c: &VoidConfig| c.slots.valid()));
    REFILL_CONFIG.get_or_init(|| load_config("refill.json", |c: &RefillConfig| c.slots().valid()));
    TOOL_SWAPPER_CONFIG.get_or_init(|| {
        load_config("tool_swapper.json", |c: &ToolSwapperConfig| {
            (1..=20).contains(&c.filter_slots) && (1..=6).contains(&c.slots_in_row)
        })
    });
    ALCHEMY_CONFIG.get_or_init(|| {
        load_config("alchemy.json", |c: &AlchemyConfig| {
            (1..=20).contains(&c.filter_slots) && (1..=20).contains(&c.advanced_filter_slots)
        })
    });
}

fn load_slot_config(file: &str) -> FilterSlotConfig {
    load_config(file, FilterSlotConfig::valid)
}

fn load_config<T: serde::de::DeserializeOwned + Default>(
    file: &str,
    valid: impl Fn(&T) -> bool,
) -> T {
    match std::fs::read(moddedmc_api::data_dir().join(file)) {
        Ok(bytes) => serde_json::from_slice::<T>(&bytes)
            .ok()
            .filter(valid)
            .unwrap_or_else(|| {
                moddedmc_api::warn(&format!(
                    "Backpacks: invalid {file}; using release defaults"
                ));
                T::default()
            }),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => T::default(),
        Err(_) => {
            moddedmc_api::warn(&format!(
                "Backpacks: cannot read {file}; using release defaults"
            ));
            T::default()
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum Primary {
    #[default]
    Item,
    Mod,
    Tags,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum Direction {
    #[default]
    Both,
    Input,
    Output,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum VoidMode {
    #[default]
    Always,
    SlotOverflow,
    StorageOverflow,
}

impl VoidMode {
    fn allowed(self, always_enabled: bool) -> Self {
        if self == Self::Always && !always_enabled {
            Self::SlotOverflow
        } else {
            self
        }
    }

    pub(super) fn next(self, advanced: bool) -> Self {
        self.next_with_policy(
            VOID_CONFIG
                .get()
                .copied()
                .unwrap_or_default()
                .always_enabled(advanced),
        )
    }

    fn next_with_policy(self, always_enabled: bool) -> Self {
        match self.allowed(always_enabled) {
            Self::Always => Self::SlotOverflow,
            Self::SlotOverflow => Self::StorageOverflow,
            Self::StorageOverflow => Self::Always.allowed(always_enabled),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(super) struct VoidFluid {
    pub id: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub components: Vec<u8>,
}

impl VoidFluid {
    fn valid(&self) -> bool {
        super::storage_config::valid_id(&self.id)
            && self.id.len() <= 256
            && self.components.len()
                <= moddedmc_api::services::carried_storage::MAX_FLUID_COMPONENTS
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(super) struct Filter {
    pub enabled: bool,
    pub allow: bool,
    pub storage: bool,
    pub primary: Primary,
    pub durability: bool,
    pub components: bool,
    pub any_tag: bool,
    pub tags: Vec<String>,
    pub direction: Direction,
    pub templates: Vec<Stack>,
    // 0 = ANY, 1 = main hand, 2 = offhand, 3..=11 = hotbar 1..9.
    pub targets: Vec<u8>,
    pub block_pick: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub compact_non_reversible: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub compact_in_gui: bool,
    #[serde(default)]
    pub void_mode: VoidMode,
    #[serde(default, skip_serializing_if = "is_false")]
    pub void_in_gui: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub void_fluids: Vec<Option<VoidFluid>>,
    #[serde(
        default,
        skip_serializing_if = "super::player_upgrades::Feeding::is_default"
    )]
    pub feeding: super::player_upgrades::Feeding,
    #[serde(default, skip_serializing_if = "super::magnet::Pickup::is_default")]
    pub magnet: super::magnet::Pickup,
    #[serde(
        default,
        skip_serializing_if = "super::tool_swapper::Settings::is_default"
    )]
    pub tool_swapper: super::tool_swapper::Settings,
    #[serde(default, skip_serializing_if = "super::alchemy::Settings::is_default")]
    pub alchemy: super::alchemy::Settings,
}

fn is_false(value: &bool) -> bool {
    !*value
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Io,
    Pickup,
    Magnet,
    Refill,
    Restock,
    Deposit,
    Compacting,
    Void,
    Feeding,
    ToolSwapper,
    Alchemy,
}

pub(super) fn kind(raw: &[u8]) -> Option<(Kind, bool, usize)> {
    let id = single_item_id(raw)?;
    let name = id.strip_prefix(super::NS)?;
    let advanced = name.starts_with("advanced_");
    let kind = match name.strip_prefix("advanced_").unwrap_or(name) {
        "filter_upgrade" => Kind::Io,
        "pickup_upgrade" => Kind::Pickup,
        "magnet_upgrade" => Kind::Magnet,
        "refill_upgrade" => Kind::Refill,
        "restock_upgrade" => Kind::Restock,
        "deposit_upgrade" => Kind::Deposit,
        "compacting_upgrade" => Kind::Compacting,
        "void_upgrade" => Kind::Void,
        "feeding_upgrade" => Kind::Feeding,
        "tool_swapper_upgrade" if advanced => Kind::ToolSwapper,
        "alchemy_upgrade" => Kind::Alchemy,
        _ => return None,
    };
    let slots = match (kind, advanced) {
        (Kind::Io, _) => IO_CONFIG.get().copied().unwrap_or_default().slots(advanced),
        (Kind::Pickup, _) => PICKUP_CONFIG
            .get()
            .copied()
            .unwrap_or_default()
            .slots(advanced),
        (Kind::Feeding, _) => FEEDING_CONFIG
            .get()
            .copied()
            .unwrap_or_default()
            .slots(advanced),
        (Kind::Magnet, _) => super::magnet::filter_slots(advanced),
        (Kind::Deposit, _) => DEPOSIT_CONFIG
            .get()
            .copied()
            .unwrap_or_default()
            .slots(advanced),
        (Kind::Restock, _) => RESTOCK_CONFIG
            .get()
            .copied()
            .unwrap_or_default()
            .slots(advanced),
        (Kind::Compacting, _) => COMPACTING_CONFIG
            .get()
            .copied()
            .unwrap_or_default()
            .slots(advanced),
        (Kind::Void, _) => VOID_CONFIG
            .get()
            .copied()
            .unwrap_or_default()
            .slots
            .slots(advanced),
        (Kind::Refill, _) => REFILL_CONFIG
            .get()
            .copied()
            .unwrap_or_default()
            .slots()
            .slots(advanced),
        (Kind::ToolSwapper, _) => {
            TOOL_SWAPPER_CONFIG
                .get()
                .copied()
                .unwrap_or_default()
                .filter_slots
        }
        (Kind::Alchemy, _) => {
            let config = ALCHEMY_CONFIG.get().copied().unwrap_or_default();
            if advanced {
                config.advanced_filter_slots
            } else {
                config.filter_slots
            }
        }
    };
    Some((kind, advanced, slots))
}

fn configured_row_width(kind: Kind, advanced: bool) -> usize {
    let config = match kind {
        Kind::Io => IO_CONFIG.get(),
        Kind::Pickup => PICKUP_CONFIG.get(),
        Kind::Feeding => FEEDING_CONFIG.get(),
        Kind::Deposit => DEPOSIT_CONFIG.get(),
        Kind::Restock => RESTOCK_CONFIG.get(),
        Kind::Compacting => COMPACTING_CONFIG.get(),
        Kind::Void => VOID_CONFIG.get().map(|config| &config.slots),
        Kind::Refill => {
            return REFILL_CONFIG
                .get()
                .copied()
                .unwrap_or_default()
                .slots()
                .row_width(advanced);
        }
        Kind::ToolSwapper => {
            return TOOL_SWAPPER_CONFIG
                .get()
                .copied()
                .unwrap_or_default()
                .slots_in_row;
        }
        Kind::Magnet => return super::magnet::filter_row_width(advanced),
        Kind::Alchemy => return 8,
    };
    config.copied().unwrap_or_default().row_width(advanced)
}

fn layout_slot(count: usize, width: usize, index: usize, paired: bool, target: bool) -> usize {
    // The managed menu has five storage rows and a separate control row.
    // Refill needs a target control next to every template.
    let width = width.clamp(count.div_ceil(5).max(1), if paired { 4 } else { 6 });
    9 * (index / width) + index % width + if target { 5 } else { 0 }
}

pub(super) fn menu_slot(
    kind: Kind,
    advanced: bool,
    count: usize,
    index: usize,
    target: bool,
) -> usize {
    if kind == Kind::Alchemy {
        return index % super::alchemy::PAGE_SLOTS;
    }
    layout_slot(
        count,
        configured_row_width(kind, advanced),
        index,
        kind == Kind::Refill && advanced,
        target,
    )
}

pub(super) fn ghost(raw: &[u8]) -> Option<Vec<u8>> {
    let mut fields = stack_fields(raw)?;
    if !matches!(fields.get("count"), Some(Value::Int(n)) if *n > 0) {
        return None;
    }
    item_id(raw)?;
    fields.insert("count".into(), Value::Int(1));
    fastnbt::to_bytes(&fields).ok()
}

impl Filter {
    pub fn cooking(slots: usize) -> Self {
        Self {
            enabled: true,
            allow: true,
            storage: false,
            primary: Primary::Item,
            durability: false,
            components: false,
            any_tag: true,
            tags: Vec::new(),
            direction: Direction::Both,
            templates: vec![None; slots],
            targets: vec![0; slots],
            block_pick: false,
            compact_non_reversible: false,
            compact_in_gui: false,
            void_mode: VoidMode::Always,
            void_in_gui: false,
            void_fluids: Vec::new(),
            feeding: Default::default(),
            magnet: Default::default(),
            tool_swapper: Default::default(),
            alchemy: Default::default(),
        }
    }
    pub fn has_saved_settings(raw: &[u8]) -> bool {
        custom_data(raw).is_some_and(|data| data.contains_key(KEY))
    }

    pub fn read(raw: &[u8]) -> Option<Self> {
        let (kind, advanced, slots) = kind(raw)?;
        Self::read_with_slots(raw, kind, advanced, slots)
    }

    pub(super) fn read_with_slots(
        raw: &[u8],
        kind: Kind,
        advanced: bool,
        slots: usize,
    ) -> Option<Self> {
        let mut settings = match custom_data(raw).and_then(|mut data| data.remove(KEY)) {
            Some(Value::ByteArray(bytes)) => {
                let bytes: Vec<u8> = bytes.iter().map(|b| *b as u8).collect();
                serde_json::from_slice::<Self>(&bytes).ok()?
            }
            Some(_) => return None,
            None => Self {
                enabled: true,
                allow: matches!(kind, Kind::Refill | Kind::Void),
                storage: false,
                primary: Primary::Item,
                durability: false,
                components: false,
                any_tag: true,
                tags: Vec::new(),
                direction: Direction::Both,
                templates: vec![],
                targets: vec![],
                block_pick: false,
                compact_non_reversible: false,
                compact_in_gui: false,
                void_mode: VoidMode::Always,
                void_in_gui: false,
                void_fluids: Vec::new(),
                feeding: Default::default(),
                magnet: Default::default(),
                tool_swapper: Default::default(),
                alchemy: Default::default(),
            },
        };
        // Configurable filters may have been saved with a larger slot count.
        // Retain the active prefix; excess ghost templates are not physical items.
        if settings.templates.len() > 20
            || settings.void_fluids.len() > 20
            || settings.void_fluids.iter().flatten().any(|f| !f.valid())
            || kind == Kind::Alchemy && !settings.alchemy.valid()
            || settings.targets.len() > 20
            || settings.targets.iter().any(|&t| t > 11)
            || settings
                .templates
                .iter()
                .flatten()
                .any(|s| single_item_id(s).is_none())
        {
            return None;
        }
        // Tier recipes preserve the component patch; expand new slots without
        // replacing existing templates.
        settings.templates.resize(slots, None);
        settings.targets.resize(slots, 0);
        if kind == Kind::Alchemy {
            settings.alchemy.resize(slots);
            if !advanced {
                settings.alchemy.reset_advanced();
            }
        }
        if !advanced {
            settings.primary = Primary::Item;
            settings.durability = false;
            settings.components = false;
            settings.targets.fill(0);
            settings.block_pick = false;
        }
        if matches!(
            kind,
            Kind::Compacting | Kind::Void | Kind::Feeding | Kind::ToolSwapper
        ) {
            settings.storage = false;
        }
        if kind == Kind::Void {
            settings.void_fluids.resize(slots, None);
            settings.void_mode = settings.void_mode.allowed(
                VOID_CONFIG
                    .get()
                    .copied()
                    .unwrap_or_default()
                    .always_enabled(advanced),
            );
        } else {
            settings.void_fluids.clear();
        }
        Some(settings)
    }

    pub fn set_void_fluid(&mut self, slot: usize, cursor: &[u8]) -> bool {
        let Some(target) = self.void_fluids.get_mut(slot) else {
            return false;
        };
        let replacement = if cursor.is_empty() {
            None
        } else {
            let Some(resource) = super::tank::filter_resource(cursor) else {
                return false;
            };
            let fluid = VoidFluid {
                id: resource.id,
                components: resource.components,
            };
            if !fluid.valid() {
                return false;
            }
            Some(fluid)
        };
        *target = replacement;
        true
    }

    pub fn write(&self, raw: &[u8]) -> Option<Vec<u8>> {
        kind(raw)?;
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
        custom.insert(
            KEY.into(),
            Value::ByteArray(fastnbt::ByteArray::new(
                serde_json::to_vec(self)
                    .ok()?
                    .into_iter()
                    .map(|b| b as i8)
                    .collect(),
            )),
        );
        let bytes = fastnbt::to_bytes(&fields).ok()?;
        if bytes.len() > moddedmc_api::stacks::MAX_STACK_BYTES {
            return None;
        }
        Self::read(&bytes)?;
        Some(bytes)
    }

    pub fn set_template(&mut self, slot: usize, raw: Option<&[u8]>) -> bool {
        if slot >= self.templates.len() {
            return false;
        }
        let template = match raw {
            Some(raw) => match ghost(raw) {
                Some(s) => Some(s),
                None => return false,
            },
            None => None,
        };
        if let Some(ref template) = template
            && self
                .templates
                .iter()
                .enumerate()
                .any(|(i, s)| i != slot && super::same_stack(s, &Some(template.clone())))
        {
            return false;
        }
        self.templates[slot] = template;
        if self.templates[slot].is_none() {
            self.targets[slot] = 0;
        }
        true
    }

    pub fn set_upgrade_template(
        &mut self,
        kind: Kind,
        slot: usize,
        raw: Option<&[u8]>,
        native: Option<&impl Native>,
    ) -> bool {
        if matches!(kind, Kind::Io | Kind::Pickup) {
            native.is_some_and(|native| self.set_io_template(slot, raw, native))
        } else {
            self.set_template(slot, raw)
        }
    }

    /// Upstream filter slots reject an ItemResource already present in the
    /// filter. Compare effective components, including damage, rather than
    /// just the serialized component patch.
    pub fn set_io_template(
        &mut self,
        slot: usize,
        raw: Option<&[u8]>,
        native: &impl Native,
    ) -> bool {
        if let Some(raw) = raw {
            let Some(template) = ghost(raw) else {
                return false;
            };
            let id = item_id(&template);
            for (index, existing) in self.templates.iter().enumerate() {
                if index != slot
                    && let Some(existing) = existing
                    && item_id(existing) == id
                    && native.components(existing, &template, true, true) != Some(false)
                {
                    return false;
                }
            }
        }
        self.set_template(slot, raw)
    }

    fn resource_matches(&self, template: &[u8], raw: &[u8], native: &impl Native) -> Option<bool> {
        let a = item_id(template)?;
        let b = item_id(raw)?;
        let primary = match self.primary {
            Primary::Item => a == b,
            Primary::Mod => a.split(':').next() == b.split(':').next(),
            // Storage mode uses stackMatchesFilter directly, not the tag predicate.
            Primary::Tags => true,
        };
        if !primary {
            return Some(false);
        }
        if self.components || self.durability {
            native.components(template, raw, self.components, self.durability)
        } else {
            Some(true)
        }
    }

    pub fn matches(
        &self,
        raw: &[u8],
        storage: &[Stack],
        memory: &super::settings::Settings,
        native: &impl Native,
    ) -> Option<bool> {
        ghost(raw)?;
        if self.storage {
            for template in storage.iter().flatten() {
                if self.resource_matches(template, raw, native)? {
                    return Some(true);
                }
            }
            for template in memory.memory.values() {
                if memory.matches(template, raw, native) {
                    return Some(true);
                }
            }
            return Some(false);
        }
        let matched = if self.primary == Primary::Tags {
            let mut matched = !self.any_tag;
            for tag in &self.tags {
                let member = native.tag(raw, tag)?;
                if self.any_tag && member {
                    matched = true;
                    break;
                }
                if !self.any_tag && !member {
                    matched = false;
                    break;
                }
            }
            matched
        } else {
            let mut matched = false;
            for template in self.templates.iter().flatten() {
                if self.resource_matches(template, raw, native)? {
                    matched = true;
                    break;
                }
            }
            matched
        };
        Some(matched == self.allow)
    }
}

pub(super) trait Native {
    fn components(&self, a: &[u8], b: &[u8], components: bool, damage: bool) -> Option<bool>;
    fn tag(&self, raw: &[u8], tag: &str) -> Option<bool>;
    fn hover_name(&self, _raw: &[u8]) -> Option<String> {
        None
    }
}

impl Native for moddedmc_api::stacks::ItemStacks {
    fn components(&self, a: &[u8], b: &[u8], components: bool, damage: bool) -> Option<bool> {
        self.matches_components(a, b, components, damage)
    }
    fn tag(&self, raw: &[u8], tag: &str) -> Option<bool> {
        self.in_tag(raw, tag)
    }
    fn hover_name(&self, raw: &[u8]) -> Option<String> {
        let localization = moddedmc_api::text_localization::require().ok()?;
        for key in ["minecraft:custom_name", "minecraft:item_name"] {
            if let Some(bytes) = self.component(raw, key) {
                let value = super::stack_fields(&bytes)?.remove("value")?;
                let json = serde_json::to_string(&value).ok()?;
                return localization.resolve(&json);
            }
        }
        None
    }
}

/// StorageInventorySlot.java:16,31–37 uses the raw inventory handler, including
/// memory-slot restrictions but without the external I/O wrapper.
pub(super) fn manual_slot_allowed(
    bag: &super::Bag,
    slot: usize,
    raw: &[u8],
    native: &impl Native,
) -> bool {
    bag.settings.accepts(slot, raw, native)
}

/// InventoryModificationHandler.java:20–35 starts with raw storage, while
/// InceptionInventoryHandler.java:45–54 wraps each child in its I/O handler.
pub(super) fn processing_allowed(
    bag: &super::Bag,
    through_inception: bool,
    raw: &[u8],
    input: bool,
    native: &impl Native,
) -> bool {
    !through_inception || io_allowed(&bag.upgrades, raw, input, &bag.items, &bag.settings, native)
}

/// Multiple enabled I/O filters: OR for all allowlists, AND if any blocklist.
pub(super) fn io_allowed(
    upgrades: &[Stack],
    raw: &[u8],
    input: bool,
    storage: &[Stack],
    memory: &super::settings::Settings,
    native: &impl Native,
) -> bool {
    let mut filters = Vec::new();
    for upgrade in upgrades.iter().flatten() {
        if kind(upgrade).is_some_and(|(k, _, _)| k == Kind::Io) {
            let Some(filter) = Filter::read(upgrade) else {
                return false;
            };
            if filter.enabled
                && (filter.direction == Direction::Both
                    || (input && filter.direction == Direction::Input)
                    || (!input && filter.direction == Direction::Output))
            {
                filters.push(filter);
            }
        }
    }
    if filters.is_empty() {
        return true;
    }
    let all = filters.iter().any(|f| !f.allow);
    let mut results = Vec::new();
    for f in filters {
        let Some(result) = f.matches(raw, storage, memory, native) else {
            return false;
        };
        results.push(result);
    }
    if all {
        results.into_iter().all(|m| m)
    } else {
        results.into_iter().any(|m| m)
    }
}

#[cfg(test)]
mod tests {
    use super::super::settings::Settings;
    use super::*;
    struct Fake;
    impl Native for Fake {
        fn components(&self, a: &[u8], b: &[u8], _: bool, _: bool) -> Option<bool> {
            Some(ghost(a)? == ghost(b)? || super::super::same_stack(&ghost(a), &ghost(b)))
        }
        fn tag(&self, raw: &[u8], tag: &str) -> Option<bool> {
            Some(item_id(raw)? == "minecraft:diamond" && tag == "c:gems")
        }
    }
    fn stack(id: &str) -> Vec<u8> {
        super::super::marker(id).unwrap()
    }
    #[test]
    fn configured_row_layout_fits_every_supported_capacity_without_control_overlap() {
        for count in 1..=20 {
            for width in 1..=6 {
                for paired in [false, true] {
                    let mut used = std::collections::HashSet::new();
                    for index in 0..count {
                        let ghost = layout_slot(count, width, index, paired, false);
                        assert!(ghost < 45);
                        assert!(used.insert(ghost));
                        if paired {
                            let target = layout_slot(count, width, index, paired, true);
                            assert!(target < 45);
                            assert!(used.insert(target));
                        } else {
                            assert!(!(32..=34).contains(&ghost));
                        }
                    }
                }
            }
        }
    }
    #[test]
    #[expect(clippy::unwrap_used, reason = "fixture assertions")]
    fn refill_and_tool_swapper_config_preserves_release_defaults_and_active_settings() {
        let refill: RefillConfig = serde_json::from_str(r#"{"advancedFilterSlots":20}"#).unwrap();
        assert_eq!(refill.slots().slots(false), 6);
        assert_eq!(refill.slots().slots(true), 20);
        let raw = stack("sophisticatedbackpacks:advanced_refill_upgrade");
        let mut state = Filter::read_with_slots(&raw, Kind::Refill, true, 20).unwrap();
        state.templates[0] = Some(stack("minecraft:stone"));
        state.targets[0] = 3;
        state.templates[19] = Some(stack("minecraft:diamond"));
        state.targets[19] = 11;
        state.block_pick = true;
        let saved = state.write(&raw).unwrap();
        let reduced = Filter::read_with_slots(&saved, Kind::Refill, true, 2).unwrap();
        assert_eq!(reduced.targets, vec![3, 0]);
        assert!(reduced.block_pick);
        let saved = reduced.write(&saved).unwrap();
        let expanded = Filter::read_with_slots(&saved, Kind::Refill, true, 20).unwrap();
        assert!(expanded.templates[19].is_none());
        assert_eq!(expanded.targets[19], 0);

        let tool: ToolSwapperConfig = serde_json::from_str(r#"{"filterSlots":20}"#).unwrap();
        let raw = stack("sophisticatedbackpacks:advanced_tool_swapper_upgrade");
        let mut state =
            Filter::read_with_slots(&raw, Kind::ToolSwapper, true, tool.filter_slots).unwrap();
        state.templates[19] = Some(stack("minecraft:diamond_pickaxe"));
        state.tool_swapper.swap_weapon = false;
        let saved = state.write(&raw).unwrap();
        let reduced = Filter::read_with_slots(&saved, Kind::ToolSwapper, true, 8).unwrap();
        assert_eq!(reduced.templates.len(), 8);
        assert!(!reduced.tool_swapper.swap_weapon);
    }

    #[test]
    #[expect(clippy::unwrap_used, reason = "fixture assertions")]
    fn void_policy_keeps_overflow_modes_and_excludes_always_when_disabled() {
        let config: VoidConfig =
            serde_json::from_str(r#"{"filterSlots":5,"voidAlwaysEnabled":false}"#).unwrap();
        assert_eq!(config.slots.slots(false), 5);
        assert_eq!(config.slots.slots(true), 16);
        assert!(!config.always_enabled(false));
        assert!(config.always_enabled(true));
        assert_eq!(VoidMode::Always.allowed(false), VoidMode::SlotOverflow);
        assert_eq!(
            VoidMode::SlotOverflow.next_with_policy(false),
            VoidMode::StorageOverflow
        );
        assert_eq!(
            VoidMode::StorageOverflow.next_with_policy(false),
            VoidMode::SlotOverflow
        );
        assert_eq!(
            VoidMode::StorageOverflow.next_with_policy(true),
            VoidMode::Always
        );
    }

    #[test]
    #[expect(clippy::unwrap_used, reason = "fixture assertions")]
    fn configurable_transfer_and_processing_filters_preserve_active_prefix() {
        for (name, kind) in [
            ("deposit", Kind::Deposit),
            ("restock", Kind::Restock),
            ("compacting", Kind::Compacting),
            ("void", Kind::Void),
        ] {
            for advanced in [false, true] {
                let prefix = if advanced { "advanced_" } else { "" };
                let raw = stack(&format!("sophisticatedbackpacks:{prefix}{name}_upgrade"));
                let mut filter = Filter::read_with_slots(&raw, kind, advanced, 20).unwrap();
                let stone = stack("minecraft:stone");
                filter.templates[0] = Some(stone.clone());
                filter.templates[19] = Some(stack("minecraft:diamond"));
                filter.allow = true;
                let saved = filter.write(&raw).unwrap();
                let reduced = Filter::read_with_slots(&saved, kind, advanced, 2).unwrap();
                assert_eq!(reduced.templates.len(), 2);
                assert_eq!(reduced.templates[0], Some(stone));
                assert!(reduced.templates[1].is_none());
                assert!(reduced.allow);
                let saved = reduced.write(&saved).unwrap();
                let expanded = Filter::read_with_slots(&saved, kind, advanced, 20).unwrap();
                assert!(expanded.templates[19].is_none());
            }
        }
    }
    #[test]
    #[expect(clippy::unwrap_used, reason = "fixture assertions")]
    fn configured_io_slots_resize_saved_ghost_templates() {
        let config: FilterSlotConfig =
            serde_json::from_str(r#"{"filterSlots":1,"advancedFilterSlots":20}"#).unwrap();
        assert!(config.valid());
        assert!(
            !FilterSlotConfig {
                filter_slots: 0,
                ..config
            }
            .valid()
        );
        assert!(
            !FilterSlotConfig {
                advanced_filter_slots: 21,
                ..config
            }
            .valid()
        );
        let raw = stack("sophisticatedbackpacks:advanced_filter_upgrade");
        let mut filter = Filter::read_with_slots(&raw, Kind::Io, true, config.slots(true)).unwrap();
        assert_eq!(filter.templates.len(), 20);
        let stone = stack("minecraft:stone");
        assert!(filter.set_io_template(0, Some(&stone), &Fake));
        assert!(filter.set_io_template(19, Some(&stack("minecraft:diamond")), &Fake));
        let saved = filter.write(&raw).unwrap();
        let reduced = Filter::read_with_slots(&saved, Kind::Io, true, config.slots(false)).unwrap();
        assert_eq!(reduced.templates.len(), 1);
        assert_eq!(
            stack_fields(reduced.templates[0].as_deref().unwrap()),
            stack_fields(&stone)
        );
        assert_eq!(reduced.targets.len(), 1);
    }
    #[test]
    #[expect(clippy::unwrap_used, reason = "fixture assertions")]
    fn configured_pickup_slots_resize_and_preserve_active_templates() {
        let config: FilterSlotConfig =
            serde_json::from_str(r#"{"filterSlots":2,"advancedFilterSlots":20}"#).unwrap();
        assert!(config.valid());
        let raw = stack("sophisticatedbackpacks:advanced_pickup_upgrade");
        let mut filter =
            Filter::read_with_slots(&raw, Kind::Pickup, true, config.slots(true)).unwrap();
        let stone = stack("minecraft:stone");
        let diamond = stack("minecraft:diamond");
        filter.templates[0] = Some(stone.clone());
        filter.templates[19] = Some(diamond);
        let saved = filter.write(&raw).unwrap();
        let reduced =
            Filter::read_with_slots(&saved, Kind::Pickup, true, config.slots(false)).unwrap();
        assert_eq!(reduced.templates.len(), 2);
        assert_eq!(
            stack_fields(reduced.templates[0].as_deref().unwrap()),
            stack_fields(&stone)
        );
        assert!(reduced.templates[1].is_none());
        let saved = reduced.write(&saved).unwrap();
        let expanded =
            Filter::read_with_slots(&saved, Kind::Pickup, true, config.slots(true)).unwrap();
        assert!(expanded.templates[19].is_none());
    }
    #[test]
    #[expect(clippy::unwrap_used, reason = "fixture assertions")]
    fn configured_magnet_slots_preserve_active_templates_and_pickup_toggles() {
        let raw = stack("sophisticatedbackpacks:advanced_magnet_upgrade");
        let mut filter = Filter::read_with_slots(&raw, Kind::Magnet, true, 20).unwrap();
        let stone = stack("minecraft:stone");
        filter.templates[0] = Some(stone.clone());
        filter.templates[19] = Some(stack("minecraft:diamond"));
        filter.magnet.items = false;
        filter.magnet.xp = false;
        let saved = filter.write(&raw).unwrap();
        let reduced = Filter::read_with_slots(&saved, Kind::Magnet, true, 2).unwrap();
        assert_eq!(reduced.templates.len(), 2);
        assert_eq!(
            stack_fields(reduced.templates[0].as_deref().unwrap()),
            stack_fields(&stone)
        );
        assert_eq!(reduced.magnet, filter.magnet);
        let saved = reduced.write(&saved).unwrap();
        let expanded = Filter::read_with_slots(&saved, Kind::Magnet, true, 20).unwrap();
        assert!(expanded.templates[19].is_none());
    }
    #[test]
    #[expect(clippy::unwrap_used, reason = "fixture assertions")]
    fn configured_feeding_slots_resize_and_preserve_policy() {
        let config: FilterSlotConfig =
            serde_json::from_str(r#"{"filterSlots":2,"advancedFilterSlots":20}"#).unwrap();
        assert!(config.valid());
        for (id, advanced) in [
            ("sophisticatedbackpacks:feeding_upgrade", false),
            ("sophisticatedbackpacks:advanced_feeding_upgrade", true),
        ] {
            let raw = stack(id);
            let slots = config.slots(advanced);
            let mut filter = Filter::read_with_slots(&raw, Kind::Feeding, advanced, slots).unwrap();
            assert_eq!(filter.templates.len(), slots);
            let apple = stack("minecraft:apple");
            filter.templates[0] = Some(apple.clone());
            filter.templates[slots - 1] = Some(stack("minecraft:bread"));
            filter.allow = true;
            filter.feeding.level = super::super::player_upgrades::HungerLevel::Full;
            filter.feeding.immediate_when_hurt = false;
            let saved = filter.write(&raw).unwrap();
            let reduced = Filter::read_with_slots(&saved, Kind::Feeding, advanced, 1).unwrap();
            assert_eq!(reduced.templates.len(), 1);
            assert_eq!(
                stack_fields(reduced.templates[0].as_deref().unwrap()),
                stack_fields(&apple)
            );
            assert!(reduced.allow);
            assert_eq!(reduced.feeding, filter.feeding);
            let resized = reduced.write(&saved).unwrap();
            let expanded =
                Filter::read_with_slots(&resized, Kind::Feeding, advanced, slots).unwrap();
            assert!(expanded.templates[slots - 1].is_none());
            assert!(expanded.allow);
            assert_eq!(expanded.feeding, filter.feeding);
        }
    }
    #[test]
    fn pickup_ghost_slots_reject_equivalent_effective_resources() {
        check_effective_resource_ghost_slots(["pickup_upgrade", "advanced_pickup_upgrade"]);
    }

    #[test]
    fn io_ghost_slots_reject_equivalent_effective_resources() {
        check_effective_resource_ghost_slots(["filter_upgrade", "advanced_filter_upgrade"]);
    }

    #[expect(clippy::unwrap_used, reason = "fixture assertions")]
    fn check_effective_resource_ghost_slots(ids: [&str; 2]) {
        struct EffectiveDamage;
        impl Native for EffectiveDamage {
            fn components(
                &self,
                a: &[u8],
                b: &[u8],
                components: bool,
                damage: bool,
            ) -> Option<bool> {
                assert!(components && damage);
                fn damage_of(raw: &[u8]) -> Option<i32> {
                    match stack_fields(raw)?.get("components") {
                        None => Some(0),
                        Some(Value::Compound(c)) => match c.get("minecraft:damage") {
                            None => Some(0),
                            Some(Value::Int(n)) => Some(*n),
                            _ => None,
                        },
                        _ => None,
                    }
                }
                Some(damage_of(a)? == damage_of(b)?)
            }
            fn tag(&self, _: &[u8], _: &str) -> Option<bool> {
                None
            }
        }
        let pickaxe = stack("minecraft:diamond_pickaxe");
        let with_damage = |damage| {
            let mut fields = stack_fields(&pickaxe).unwrap();
            fields.insert(
                "components".into(),
                Value::Compound(HashMap::from([(
                    "minecraft:damage".into(),
                    Value::Int(damage),
                )])),
            );
            fastnbt::to_bytes(&fields).unwrap()
        };
        let explicit_zero = with_damage(0);
        let worn = with_damage(1);
        for id in ids {
            let raw = stack(&format!("sophisticatedbackpacks:{id}"));
            let (upgrade_kind, _, _) = kind(&raw).unwrap();
            let mut filter = Filter::read(&raw).unwrap();
            assert!(filter.set_upgrade_template(
                upgrade_kind,
                0,
                Some(&pickaxe),
                Some(&EffectiveDamage)
            ));
            assert!(!filter.set_upgrade_template(
                upgrade_kind,
                1,
                Some(&explicit_zero),
                Some(&EffectiveDamage)
            ));
            assert!(filter.templates[1].is_none());
            assert!(filter.set_upgrade_template(
                upgrade_kind,
                1,
                Some(&worn),
                Some(&EffectiveDamage)
            ));
            assert!(filter.set_upgrade_template(
                upgrade_kind,
                2,
                Some(&stack("minecraft:iron_pickaxe")),
                Some(&EffectiveDamage)
            ));
            assert!(filter.set_upgrade_template(upgrade_kind, 0, None, Some(&EffectiveDamage)));
            assert!(filter.set_upgrade_template(
                upgrade_kind,
                0,
                Some(&explicit_zero),
                Some(&EffectiveDamage)
            ));
            assert_eq!(Filter::read(&filter.write(&raw).unwrap()), Some(filter));
        }
    }

    #[test]
    fn persistent_templates_and_upgrade_tier_expansion() {
        let raw = stack("sophisticatedbackpacks:pickup_upgrade");
        let mut filter = Filter::read(&raw).unwrap();
        let diamond = stack("minecraft:diamond");
        assert!(
            filter
                .matches(&diamond, &[], &Settings::default(), &Fake)
                .unwrap()
        );
        filter.allow = true;
        assert!(
            !filter
                .matches(&diamond, &[], &Settings::default(), &Fake)
                .unwrap()
        );
        assert!(filter.set_template(0, Some(&diamond)));
        assert!(!filter.set_template(1, Some(&diamond)));
        let saved = filter.write(&raw).unwrap();
        assert_eq!(Filter::read(&saved), Some(filter.clone()));
        let mut fields = stack_fields(&saved).unwrap();
        fields.insert(
            "id".into(),
            Value::String("sophisticatedbackpacks:advanced_pickup_upgrade".into()),
        );
        let upgraded = Filter::read(&fastnbt::to_bytes(&fields).unwrap()).unwrap();
        assert_eq!(upgraded.templates.len(), 16);
        assert_eq!(upgraded.templates[0], filter.templates[0]);
        assert!(
            upgraded
                .matches(&diamond, &[], &Settings::default(), &Fake)
                .unwrap()
        );
    }
    #[test]
    fn magnet_settings_survive_basic_to_advanced_upgrade() {
        let basic = stack("sophisticatedbackpacks:magnet_upgrade");
        let mut settings = Filter::read(&basic).unwrap();
        assert_eq!(settings.templates.len(), 9);
        settings.magnet.items = false;
        settings.magnet.xp = false;
        assert!(settings.set_template(8, Some(&stack("minecraft:diamond"))));
        let saved = settings.write(&basic).unwrap();
        assert_eq!(Filter::read(&saved), Some(settings.clone()));
        let mut fields = stack_fields(&saved).unwrap();
        fields.insert(
            "id".into(),
            Value::String("sophisticatedbackpacks:advanced_magnet_upgrade".into()),
        );
        let advanced = Filter::read(&fastnbt::to_bytes(&fields).unwrap()).unwrap();
        assert_eq!(advanced.templates.len(), 16);
        assert_eq!(advanced.templates[8], settings.templates[8]);
        assert_eq!(advanced.magnet, settings.magnet);
    }

    #[test]
    #[expect(clippy::unwrap_used, reason = "fixture assertions")]
    fn io_filters_apply_to_nested_io_not_manual_or_local_processing() {
        for (id, slots) in [("filter_upgrade", 9), ("advanced_filter_upgrade", 16)] {
            let raw = stack(&format!("sophisticatedbackpacks:{id}"));
            let stone = stack("minecraft:stone");
            let diamond = stack("minecraft:diamond");
            let mut filter = Filter::read(&raw).unwrap();
            assert_eq!(filter.templates.len(), slots);
            assert_eq!(filter.direction, Direction::Both);
            assert!(!filter.allow);
            filter.set_template(slots - 1, Some(&stone));
            let mut bag = super::super::Bag::new(0);
            bag.upgrades[0] = filter.write(&raw);
            assert!(manual_slot_allowed(&bag, 0, &stone, &Fake));
            for input in [true, false] {
                assert!(processing_allowed(&bag, false, &stone, input, &Fake));
                assert!(!processing_allowed(&bag, true, &stone, input, &Fake));
                assert!(processing_allowed(&bag, true, &diamond, input, &Fake));
            }
            // Manual insertion still honors remembered resources.
            bag.settings.memory.insert(0, diamond.clone());
            assert!(!manual_slot_allowed(&bag, 0, &stone, &Fake));
            assert!(manual_slot_allowed(&bag, 0, &diamond, &Fake));
            filter.direction = Direction::Input;
            filter.allow = true;
            bag.upgrades[0] = filter.write(&raw);
            assert!(!processing_allowed(&bag, true, &diamond, true, &Fake));
            assert!(processing_allowed(&bag, true, &diamond, false, &Fake));
            filter.enabled = false;
            bag.upgrades[0] = filter.write(&raw);
            assert!(processing_allowed(&bag, true, &diamond, true, &Fake));
        }
    }

    #[test]
    fn mixed_allow_block_precedence_direction_and_tags() {
        let raw = stack("sophisticatedbackpacks:advanced_filter_upgrade");
        let diamond = stack("minecraft:diamond");
        let stone = stack("minecraft:stone");
        let mut a = Filter::read(&raw).unwrap();
        a.allow = true;
        a.direction = Direction::Input;
        a.primary = Primary::Tags;
        a.tags = vec!["c:gems".into()];
        let mut b = Filter::read(&raw).unwrap();
        b.set_template(0, Some(&stone));
        let upgrades = vec![a.write(&raw), b.write(&raw)];
        assert!(io_allowed(
            &upgrades,
            &diamond,
            true,
            &[],
            &Settings::default(),
            &Fake
        ));
        assert!(!io_allowed(
            &upgrades,
            &stone,
            true,
            &[],
            &Settings::default(),
            &Fake
        ));
        assert!(!io_allowed(
            &upgrades,
            &stone,
            false,
            &[],
            &Settings::default(),
            &Fake
        ));
        a.any_tag = false;
        a.tags.push("c:other".into());
        assert!(
            !a.matches(&diamond, &[], &Settings::default(), &Fake)
                .unwrap()
        );
    }
}
