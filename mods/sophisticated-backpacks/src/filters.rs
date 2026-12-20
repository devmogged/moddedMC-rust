//! Filter policy traced to SophisticatedCore FilterLogic, ContentsFilterLogic,
//! FilterUpgradeWrapper and FilteredItemHandler in the pinned release.
use super::{
    Stack, Value, custom_data, item_id, release_settings as release, single_item_id, stack_fields,
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::OnceLock;

const KEY: &str = "moddedmc:backpack_filter";

// Missing values inherit the particular upgrade's defaults. An explicit
// null is still invalid, as it was for a required numeric field.
fn supplied<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<usize>, D::Error> {
    usize::deserialize(d).map(Some)
}

#[derive(Clone, Copy, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct FilterSlotConfig {
    #[serde(deserialize_with = "supplied")]
    filter_slots: Option<usize>,
    #[serde(deserialize_with = "supplied")]
    advanced_filter_slots: Option<usize>,
    #[serde(deserialize_with = "supplied")]
    slots_in_row: Option<usize>,
    #[serde(deserialize_with = "supplied")]
    advanced_slots_in_row: Option<usize>,
}

impl FilterSlotConfig {
    fn valid(&self) -> bool {
        [self.filter_slots, self.advanced_filter_slots]
            .into_iter()
            .flatten()
            .all(|n| (1..=20).contains(&n))
            && [self.slots_in_row, self.advanced_slots_in_row]
                .into_iter()
                .flatten()
                .all(|n| (1..=6).contains(&n))
    }

    fn layout(
        self,
        advanced: bool,
        basic: (usize, usize),
        upgraded: (usize, usize),
    ) -> (usize, usize) {
        if advanced {
            (
                self.advanced_filter_slots.unwrap_or(upgraded.0),
                self.advanced_slots_in_row.unwrap_or(upgraded.1),
            )
        } else {
            (
                self.filter_slots.unwrap_or(basic.0),
                self.slots_in_row.unwrap_or(basic.1),
            )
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
static REFILL_CONFIG: OnceLock<FilterSlotConfig> = OnceLock::new();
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
            filter_slots: release::ALCHEMY_UPGRADE,
            advanced_filter_slots: release::ADVANCED_ALCHEMY_UPGRADE,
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
            filter_slots: release::TOOL_SWAPPER_UPGRADE.0,
            slots_in_row: release::TOOL_SWAPPER_UPGRADE.1,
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
    REFILL_CONFIG.get_or_init(|| load_slot_config("refill.json"));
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
    Some((kind, advanced, configured_layout(kind, advanced).0))
}

fn configured_layout(kind: Kind, advanced: bool) -> (usize, usize) {
    let (config, basic, upgraded) = match kind {
        Kind::Io => (
            IO_CONFIG.get(),
            release::FILTER_UPGRADE,
            release::ADVANCED_FILTER_UPGRADE,
        ),
        Kind::Pickup => (
            PICKUP_CONFIG.get(),
            release::PICKUP_UPGRADE,
            release::ADVANCED_PICKUP_UPGRADE,
        ),
        Kind::Feeding => (
            FEEDING_CONFIG.get(),
            release::FEEDING_UPGRADE,
            release::ADVANCED_FEEDING_UPGRADE,
        ),
        Kind::Deposit => (
            DEPOSIT_CONFIG.get(),
            release::DEPOSIT_UPGRADE,
            release::ADVANCED_DEPOSIT_UPGRADE,
        ),
        Kind::Restock => (
            RESTOCK_CONFIG.get(),
            release::RESTOCK_UPGRADE,
            release::ADVANCED_RESTOCK_UPGRADE,
        ),
        Kind::Compacting => (
            COMPACTING_CONFIG.get(),
            release::COMPACTING_UPGRADE,
            release::ADVANCED_COMPACTING_UPGRADE,
        ),
        Kind::Void => (
            VOID_CONFIG.get().map(|c| &c.slots),
            release::VOID_UPGRADE,
            release::ADVANCED_VOID_UPGRADE,
        ),
        Kind::Refill => (
            REFILL_CONFIG.get(),
            release::REFILL_UPGRADE,
            release::ADVANCED_REFILL_UPGRADE,
        ),
        Kind::ToolSwapper => {
            let config = TOOL_SWAPPER_CONFIG.get().copied().unwrap_or_default();
            return (config.filter_slots, config.slots_in_row);
        }
        Kind::Magnet => {
            return (
                super::magnet::filter_slots(advanced),
                super::magnet::filter_row_width(advanced),
            );
        }
        Kind::Alchemy => {
            let config = ALCHEMY_CONFIG.get().copied().unwrap_or_default();
            let count = if advanced {
                config.advanced_filter_slots
            } else {
                config.filter_slots
            };
            return (count, super::alchemy::PAGE_SLOTS);
        }
    };
    config
        .copied()
        .unwrap_or_default()
        .layout(advanced, basic, upgraded)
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
        configured_layout(kind, advanced).1,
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
                // Promotion carries the Basic wrapper component into the
                // advanced stack before it has any filter settings of its own.
                enabled: if kind == Kind::ToolSwapper {
                    super::tool_swapper::component_enabled(raw)?
                } else {
                    true
                },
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
        if matches!(kind, Kind::Io | Kind::Pickup) || (kind == Kind::Refill && raw.is_some()) {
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
mod slot_tests {
    use super::FilterSlotConfig;

    #[test]
    fn overrides_inherit_missing_counts_and_widths_for_each_tier() {
        let config: FilterSlotConfig =
            serde_json::from_str(r#"{"slotsInRow":2,"advancedFilterSlots":17}"#).unwrap();
        assert!(config.valid());
        assert_eq!(config.layout(false, (6, 3), (12, 4)), (6, 2));
        assert_eq!(config.layout(true, (6, 3), (12, 4)), (17, 4));
        assert_eq!(config.layout(false, (9, 3), (16, 5)), (9, 2));
        assert!(serde_json::from_str::<FilterSlotConfig>(r#"{"filterSlots":null}"#).is_err());
        assert!(
            !serde_json::from_str::<FilterSlotConfig>(r#"{"advancedSlotsInRow":7}"#)
                .unwrap()
                .valid()
        );
    }
}

#[cfg(test)]
mod refill_template_identity_tests {
    use super::*;
    use std::cell::Cell;

    #[derive(Default)]
    struct NativeFixture {
        comparisons: Cell<usize>,
    }

    impl Native for NativeFixture {
        fn components(&self, a: &[u8], b: &[u8], components: bool, damage: bool) -> Option<bool> {
            assert!(components && damage);
            self.comparisons.set(self.comparisons.get() + 1);
            Some(effective(a)? == effective(b)?)
        }

        fn tag(&self, _raw: &[u8], _tag: &str) -> Option<bool> {
            None
        }
    }

    // Model only the actual pinned defaults represented in this fixture.
    // The existing production Io/Pickup comparator and dispatcher are tested
    // directly; this stand-in supplies the effective map at the host boundary.
    fn effective(raw: &[u8]) -> Option<Value> {
        let id = item_id(raw)?;
        let (key, default) = match id.as_str() {
            "minecraft:iron_pickaxe" => ("minecraft:damage", Value::Int(0)),
            "minecraft:shulker_box" => ("minecraft:container", Value::List(Vec::new())),
            _ => return None,
        };
        let fields = stack_fields(raw)?;
        match fields.get("components") {
            None => Some(default),
            Some(Value::Compound(patch)) => Some(patch.get(key).cloned().unwrap_or(default)),
            _ => None,
        }
    }

    fn item(id: &str, patch: Option<(&str, Value)>) -> Vec<u8> {
        let mut fields = HashMap::<String, Value>::from([
            ("id".into(), Value::String(id.into())),
            ("count".into(), Value::Int(1)),
        ]);
        if let Some((key, value)) = patch {
            fields.insert(
                "components".into(),
                Value::Compound(HashMap::from([(key.into(), value)])),
            );
        }
        fastnbt::to_bytes(&fields).unwrap()
    }

    fn box_with_one_diamond() -> Vec<u8> {
        item(
            "minecraft:shulker_box",
            Some((
                "minecraft:container",
                Value::List(vec![Value::Compound(HashMap::from([
                    ("slot".into(), Value::Int(0)),
                    (
                        "item".into(),
                        Value::Compound(HashMap::from([
                            ("id".into(), Value::String("minecraft:diamond".into())),
                            ("count".into(), Value::Int(1)),
                        ])),
                    ),
                ]))]),
            )),
        )
    }

    fn assert_existing_identity_applies_to_refill(plain: &[u8], alias: &[u8]) {
        let native = NativeFixture::default();
        for kind in [Kind::Io, Kind::Refill] {
            let mut filter = Filter::cooking(2);
            assert!(filter.set_upgrade_template(kind, 0, Some(plain), Some(&native)));
            filter.targets[0] = 2;
            let previous = filter.templates.clone();
            let comparisons = native.comparisons.get();
            assert!(!filter.set_upgrade_template(kind, 1, Some(alias), Some(&native)));
            assert_eq!(native.comparisons.get(), comparisons + 1);
            assert_eq!(filter.templates, previous);
            assert_eq!(filter.targets, vec![2, 0]);
        }
    }

    #[test]
    fn refill_rejects_explicit_default_wear_as_an_existing_resource() {
        let plain = item("minecraft:iron_pickaxe", None);
        let alias = item(
            "minecraft:iron_pickaxe",
            Some(("minecraft:damage", Value::Int(0))),
        );
        assert_existing_identity_applies_to_refill(&plain, &alias);
    }

    #[test]
    fn refill_rejects_explicit_empty_container_as_an_existing_resource() {
        let plain = item("minecraft:shulker_box", None);
        let alias = item(
            "minecraft:shulker_box",
            Some(("minecraft:container", Value::List(Vec::new()))),
        );
        assert_existing_identity_applies_to_refill(&plain, &alias);
    }

    #[test]
    fn nonzero_wear_and_filled_container_stay_distinct_and_clear_resets_one_target() {
        let native = NativeFixture::default();
        for (plain, different) in [
            (
                item("minecraft:iron_pickaxe", None),
                item(
                    "minecraft:iron_pickaxe",
                    Some(("minecraft:damage", Value::Int(7))),
                ),
            ),
            (item("minecraft:shulker_box", None), box_with_one_diamond()),
        ] {
            let original = different.clone();
            let mut filter = Filter::cooking(2);
            assert!(filter.set_upgrade_template(Kind::Refill, 0, Some(&plain), Some(&native)));
            filter.targets[0] = 2;
            assert!(filter.set_upgrade_template(Kind::Refill, 1, Some(&different), Some(&native)));
            filter.targets[1] = 4;
            assert_eq!(different, original);
            let retained = filter.templates[1].clone();
            assert!(filter.set_upgrade_template(Kind::Refill, 0, None, None::<&NativeFixture>));
            assert_eq!(filter.targets, vec![0, 4]);
            assert!(filter.templates[0].is_none());
            assert_eq!(filter.templates[1], retained);
        }
    }
}
