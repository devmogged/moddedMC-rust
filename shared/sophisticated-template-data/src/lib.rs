//! The Memory and No Sort portions of Sophisticated Core's released SettingsData.
use fastnbt::Value;
use moddedmc_api::{
    resources::RecipeCache,
    stacks::{self, ItemStacks},
};
use std::{collections::BTreeMap, sync::Arc};

const DIRECTORY: &str = "sophisticated_settingstemplates";
const MAX_TEMPLATES: usize = 128;
const MAX_SLOTS: usize = 360;
type Compound = std::collections::HashMap<String, Value>;

#[derive(Clone, Debug, PartialEq)]
pub struct Sample {
    pub id: String,
    pub raw: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Memory {
    pub ignore_components: bool,
    pub samples: BTreeMap<usize, Sample>,
}

impl Memory {
    /// Normalize already-selected menu memories to the release's one-item samples.
    /// The export codec independently rejects container/opaque payloads.
    pub fn from_settings_samples(
        ignore_components: bool,
        sources: impl IntoIterator<Item = (usize, Vec<u8>)>,
    ) -> Option<Self> {
        let mut samples = BTreeMap::new();
        for (slot, raw) in sources {
            if slot >= MAX_SLOTS {
                return None;
            }
            let mut fields: Compound = fastnbt::from_bytes(&raw).ok()?;
            let name = id(&fields)?.to_owned();
            if ignore_components {
                fields.retain(|key, _| key == "id");
            }
            fields.insert("count".into(), Value::Int(1));
            let raw = fastnbt::to_bytes(&fields).ok()?;
            if samples.insert(slot, Sample { id: name, raw }).is_some() {
                return None;
            }
        }
        Some(Self {
            ignore_components,
            samples,
        })
    }

    /// The release drops an out-of-range or currently incompatible occupied
    /// slot from the applied selection. An empty slot can remember a sample.
    pub fn applicable(
        &self,
        capacity: usize,
        stacks: ItemStacks,
        mut present: impl FnMut(usize) -> Option<Vec<u8>>,
    ) -> impl Iterator<Item = (usize, &Sample)> {
        self.samples
            .iter()
            .filter(move |&(slot, sample)| {
                *slot < capacity
                    && present(*slot).is_none_or(|actual| {
                        fastnbt::from_bytes::<Compound>(&actual)
                            .ok()
                            .and_then(|actual| id(&actual).map(|id| id == sample.id))
                            == Some(true)
                            && (self.ignore_components
                                || stacks.matches_components(&sample.raw, &actual, true, true)
                                    == Some(true))
                    })
            })
            .map(|(&slot, sample)| (slot, sample))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Template {
    pub memory: Option<Memory>,
    pub no_sort: Option<NoSort>,
    pub item_display: Option<ItemDisplay>,
}

impl Template {
    pub fn has_slot_settings(&self) -> bool {
        self.memory.is_some() || self.no_sort.is_some()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NoSort {
    pub slots: Vec<usize>,
    pub color: NoSortColor,
}

/// Released dyes in ColorToggleButton order; a missing legacy color is Lime.
#[repr(u8)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum NoSortColor {
    White,
    Orange,
    Magenta,
    LightBlue,
    Yellow,
    #[default]
    Lime,
    Pink,
    Gray,
    LightGray,
    Cyan,
    Purple,
    Blue,
    Brown,
    Green,
    Red,
    Black,
}

impl NoSortColor {
    const ALL: [Self; 16] = [
        Self::White,
        Self::Orange,
        Self::Magenta,
        Self::LightBlue,
        Self::Yellow,
        Self::Lime,
        Self::Pink,
        Self::Gray,
        Self::LightGray,
        Self::Cyan,
        Self::Purple,
        Self::Blue,
        Self::Brown,
        Self::Green,
        Self::Red,
        Self::Black,
    ];

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|color| color.name() == name)
    }

    pub const fn name(self) -> &'static str {
        DYE_NAMES[self as usize]
    }

    pub const fn cycle(self, previous: bool) -> Self {
        let last = Self::ALL.len() - 1;
        Self::ALL[(self as usize + if previous { last } else { 1 }) % Self::ALL.len()]
    }
}

#[derive(Clone, Copy)]
pub enum SlotImage {
    Item,
    Empty,
    Swatch,
}

/// Decorate only an ephemeral no-sort sample. No style can travel back into
/// saved cargo. Clear a previously authored marker from unselected samples.
pub fn no_sort_sample(
    source: &[u8],
    color: Option<NoSortColor>,
    image: SlotImage,
) -> Option<Vec<u8>> {
    const KEY: &str = "moddedmc:managed_slot_style";
    let mut stack: Compound = fastnbt::from_bytes(source).ok()?;
    if color.is_none()
        && !stack
            .get("components")
            .and_then(compound)
            .and_then(|fields| fields.get("minecraft:custom_data"))
            .and_then(compound)
            .is_some_and(|fields| fields.contains_key(KEY))
    {
        return Some(source.to_vec());
    }
    let Value::Compound(fields) = stack
        .entry("components".into())
        .or_insert_with(|| Value::Compound(Compound::new()))
    else {
        return None;
    };
    let Value::Compound(custom) = fields
        .entry("minecraft:custom_data".into())
        .or_insert_with(|| Value::Compound(Compound::new()))
    else {
        return None;
    };
    if let Some(color) = color {
        let (alpha, inset, sample_only) = match image {
            SlotImage::Item => (80, 0, 0),
            SlotImage::Empty => (80, 0, 1),
            SlotImage::Swatch => (200, 2, 1),
        };
        custom.insert(
            KEY.into(),
            Value::Compound(Compound::from([
                ("dye".into(), Value::Int(color as i32)),
                ("alpha".into(), Value::Int(alpha)),
                ("inset".into(), Value::Int(inset)),
                ("sample_only".into(), Value::Byte(sample_only)),
            ])),
        );
    } else {
        custom.remove(KEY);
        if custom.is_empty() {
            fields.remove("minecraft:custom_data");
        }
    }
    fastnbt::to_bytes(&stack).ok()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DisplaySide {
    Front,
    Left,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DisplaySlot {
    pub index: usize,
    pub rotation: u16,
    pub depth: i8,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ItemDisplay {
    pub color: u8,
    pub slots: Vec<DisplaySlot>,
    pub side: DisplaySide,
}

#[derive(Debug)]
pub struct Entry {
    pub label: String,
    pub template: Template,
}

pub type Catalog = Vec<Entry>;
static BOOK: RecipeCache<Catalog> = RecipeCache::new();

/// Retain the released namespace and file name, independent of personal names.
/// The generation is part of the selected row's identity, not just a cache key.
pub fn current() -> Option<(u64, Arc<Catalog>)> {
    let resources = moddedmc_api::resources::require().ok()?;
    let stacks = stacks::require().ok()?;
    BOOK.current_settings_templates(resources, |resources| {
        let ids = resources.list(DIRECTORY)?;
        Some(
            ids.into_iter()
                .filter_map(|id| Some((label(&id)?, id)))
                .take(MAX_TEMPLATES)
                .filter_map(|(label, id)| {
                    let source = resources.read(&id)?;
                    let binary = resources.parse_snbt_compound(&source)?;
                    let template = decode(&binary)?;
                    if template.memory.as_ref().is_some_and(|memory| {
                        memory.samples.values().any(|sample| {
                            !stacks.info(&sample.raw).is_some_and(|info| info.count == 1)
                        })
                    }) {
                        return None;
                    }
                    Some(Entry { label, template })
                })
                .collect(),
        )
    })
}

pub fn supports_export() -> bool {
    moddedmc_api::resources::require()
        .ok()
        .is_some_and(|resources| resources.supports_settings_template_export())
}

pub fn publish(
    world: moddedmc_api::content::World<'_>,
    player: &moddedmc_api::Player<'_>,
    name: &str,
    source: &str,
) -> bool {
    moddedmc_api::resources::require()
        .ok()
        .is_some_and(|resources| {
            resources.publish_settings_template(world, player, name, source.as_bytes())
        })
}

pub fn get(generation: u64, index: usize) -> Option<Template> {
    let (current, entries) = current()?;
    (generation == current).then_some(())?;
    entries.get(index).map(|entry| entry.template.clone())
}

fn label(id: &str) -> Option<String> {
    let (namespace, path) = id.split_once(':')?;
    let (root, relative) = path.split_once('/')?;
    let leaf = relative.strip_suffix(".snbt")?;
    if root != DIRECTORY || leaf.is_empty() || leaf.len() > 80 || namespace.len() > 40 {
        return None;
    }
    let mut display = String::new();
    let mut first = true;
    for ch in leaf.chars() {
        if ch == '_' || ch == '/' {
            display.push(if ch == '_' { ' ' } else { '/' });
            first = true;
        } else {
            display.push(if first { ch.to_ascii_uppercase() } else { ch });
            first = false;
        }
    }
    Some(format!("{namespace}: {display}"))
}

/// The namespaced path stays visible in the list tooltip. A compact leaf
/// fits the standard nine-column preview header in both native menus.
pub fn preview_title(label: &str) -> String {
    let display = label.split_once(": ").map_or(label, |(_, display)| display);
    let name = display.rsplit('/').next().unwrap_or(display);
    let mut chars = name.chars();
    let short: String = chars.by_ref().take(15).collect();
    if chars.next().is_some() {
        format!(
            "Datapack: {}...",
            short.chars().take(12).collect::<String>()
        )
    } else {
        format!("Datapack: {short}")
    }
}

fn compound(value: &Value) -> Option<&Compound> {
    if let Value::Compound(map) = value {
        Some(map)
    } else {
        None
    }
}

fn id(stack: &Compound) -> Option<&str> {
    if let Value::String(id) = stack.get("id")? {
        return Some(id);
    }
    None
}

fn valid_id(id: &str) -> bool {
    let Some((namespace, path)) = id.split_once(':') else {
        return false;
    };
    let resource_char = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit() || b"_.-".contains(&b);
    !namespace.is_empty()
        && !path.is_empty()
        && id != "minecraft:air"
        && namespace.bytes().all(resource_char)
        && path.bytes().all(|b| resource_char(b) || b == b'/')
}

fn sample(value: &Value, ignore_components: bool) -> Option<Sample> {
    let mut fields = if ignore_components {
        let Value::String(id) = value else {
            return None;
        };
        Compound::from([("id".into(), Value::String(id.clone()))])
    } else {
        let fields = compound(value)?;
        if !fields
            .keys()
            .all(|key| ["id", "count", "components"].contains(&key.as_str()))
            || !matches!(fields.get("count"), None | Some(Value::Int(1..)))
            || fields
                .get("components")
                .is_some_and(|data| compound(data).is_none())
        {
            return None;
        }
        fields.clone()
    };
    let id = id(&fields)?.to_owned();
    if !valid_id(&id) {
        return None;
    }
    fields.insert("count".into(), Value::Int(1));
    Some(Sample {
        raw: fastnbt::to_bytes(&fields).ok()?,
        id,
    })
}

fn memory(data: &Compound) -> Option<Memory> {
    let ignored = match data.get("ignoreNbt")? {
        Value::Byte(0) => false,
        Value::Byte(1) => true,
        _ => return None,
    };
    let items = compound(data.get("slotFilterItems")?)?;
    let stacks = compound(data.get("slotFilterStacks")?)?;
    let samples = if ignored { items } else { stacks };
    let mut selected = BTreeMap::new();
    for (slot, value) in samples {
        let index = slot.parse::<usize>().ok()?;
        if index >= MAX_SLOTS {
            continue;
        }
        if selected.insert(index, sample(value, ignored)?).is_some() {
            return None;
        }
    }
    Some(Memory {
        ignore_components: ignored,
        samples: selected,
    })
}

const DYE_NAMES: [&str; 16] = [
    "white",
    "orange",
    "magenta",
    "light_blue",
    "yellow",
    "lime",
    "pink",
    "gray",
    "light_gray",
    "cyan",
    "purple",
    "blue",
    "brown",
    "green",
    "red",
    "black",
];

fn dye(value: &Value) -> Option<u8> {
    let Value::String(name) = value else {
        return None;
    };
    DYE_NAMES
        .iter()
        .position(|&color| color == name)
        .and_then(|color| u8::try_from(color).ok())
}

fn integers(value: &Value) -> Option<Vec<i32>> {
    match value {
        Value::IntArray(list) => Some(list.iter().copied().collect()),
        Value::List(list) => list
            .iter()
            .map(|entry| match entry {
                Value::Int(index) => Some(*index),
                _ => None,
            })
            .collect(),
        _ => None,
    }
}

fn no_sort(data: &Compound) -> Option<NoSort> {
    let Value::String(color) = data.get("color")? else {
        return None;
    };
    let color = NoSortColor::from_name(color)?;
    let mut selected: Vec<_> = integers(data.get("selectedSlots")?)?
        .into_iter()
        .filter_map(|slot| usize::try_from(slot).ok().filter(|&slot| slot < MAX_SLOTS))
        .collect();
    selected.sort_unstable();
    selected.dedup();
    Some(NoSort {
        slots: selected,
        color,
    })
}

fn display_values(data: &Compound) -> Option<BTreeMap<usize, i32>> {
    data.iter()
        .map(|(slot, value)| {
            let Value::Int(value) = value else {
                return None;
            };
            Some((slot.parse::<usize>().ok()?, *value))
        })
        .collect()
}

fn item_display(data: &Compound) -> Option<ItemDisplay> {
    let color = dye(data.get("color")?)?;
    let Value::String(side) = data.get("displaySide")? else {
        return None;
    };
    let side = match side.as_str() {
        "front" => DisplaySide::Front,
        "left" => DisplaySide::Left,
        "right" => DisplaySide::Right,
        _ => return None,
    };
    let rotation = display_values(compound(data.get("slotRotations")?)?)?;
    let offset = optional(data, "slotZOffsets", display_values)?.unwrap_or_default();
    let mut seen = std::collections::BTreeSet::new();
    let mut slots = Vec::new();
    for index in integers(data.get("slotIndexes")?)? {
        let Ok(index) = usize::try_from(index) else {
            continue;
        };
        if index >= MAX_SLOTS || !seen.insert(index) {
            continue;
        }
        slots.push(DisplaySlot {
            index,
            rotation: u16::try_from(rotation.get(&index).copied().unwrap_or(0).rem_euclid(360))
                .ok()?,
            depth: i8::try_from(offset.get(&index).copied().unwrap_or(0).clamp(-16, 16)).ok()?,
        });
    }
    Some(ItemDisplay { color, slots, side })
}

fn optional<T>(
    categories: &Compound,
    key: &str,
    decode: impl FnOnce(&Compound) -> Option<T>,
) -> Option<Option<T>> {
    match categories.get(key) {
        None => Some(None),
        Some(value) => decode(compound(value)?).map(Some),
    }
}

fn decode(bytes: &[u8]) -> Option<Template> {
    let settings: Compound = fastnbt::from_bytes(bytes).ok()?;
    if !matches!(settings.get("mainSettingsContext"), Some(Value::String(s)) if s == "player" || s == "container")
        || !matches!(settings.get("searchPhrase"), Some(Value::String(_)))
    {
        return None;
    }
    let categories = compound(settings.get("categories")?)?;
    let memory = optional(categories, "memory", memory)?;
    let no_sort = optional(categories, "no_sort", no_sort)?;
    let item_display = optional(categories, "item_display", item_display)?;
    let template = Template {
        memory,
        no_sort,
        item_display,
    };
    (template.has_slot_settings() || template.item_display.is_some()).then_some(template)
}

/// Main setting scopes accepted by released Core SettingsData.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum MainSettingsContext {
    #[default]
    Player,
    Container,
}

impl MainSettingsContext {
    pub fn from_wire(value: &str) -> Option<Self> {
        match value {
            "player" => Some(Self::Player),
            "container" => Some(Self::Container),
            _ => None,
        }
    }

    pub const fn toggled(self) -> Self {
        match self {
            Self::Player => Self::Container,
            Self::Container => Self::Player,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Player => "Main settings: Player",
            Self::Container => "Main settings: Container",
        }
    }

    pub const fn wire(self) -> &'static str {
        match self {
            Self::Player => "player",
            Self::Container => "container",
        }
    }
}

/// Released Core keeps an exact search phrase with the container, separately
/// from the currently selected scope of its main settings. Old saves start
/// with a blank phrase and the release's Player scope.
#[derive(Clone, Debug, Default, Eq, PartialEq, serde::Deserialize, serde::Serialize)]
#[serde(default)]
pub struct SearchSettings {
    pub phrase: String,
    pub context: MainSettingsContext,
    pub forget_in_container: bool,
}

impl SearchSettings {
    pub const MAX_UNITS: u16 = 256;
    const MAX_BYTES: usize = 3 * Self::MAX_UNITS as usize;

    pub fn remembers(&self, player: impl FnOnce() -> bool) -> bool {
        match self.context {
            MainSettingsContext::Player => player(),
            MainSettingsContext::Container => !self.forget_in_container,
        }
    }

    pub fn initial_phrase(&self, player: impl FnOnce() -> bool) -> &str {
        if self.remembers(player) && Self::valid(&self.phrase) {
            &self.phrase
        } else {
            ""
        }
    }

    pub const fn remember_label(on: bool) -> &'static str {
        if on {
            "Remember Search: On"
        } else {
            "Remember Search: Off"
        }
    }

    pub const fn remember_icon(on: bool) -> &'static str {
        if on {
            "minecraft:spyglass"
        } else {
            "minecraft:redstone"
        }
    }

    pub fn valid(phrase: &str) -> bool {
        phrase.len() <= Self::MAX_BYTES
            && phrase.encode_utf16().count() <= usize::from(Self::MAX_UNITS)
            && !phrase.chars().any(char::is_control)
    }
}

/// Small save-wide override set, one owned registration per Sophisticated
/// port. Only opt-outs are stored; actual phrases always stay with containers.
#[derive(Clone, Copy)]
pub struct PlayerSearchPreferences(moddedmc_api::saved_data::Key);

impl PlayerSearchPreferences {
    pub fn register(
        reg: &mut moddedmc_api::Registry<'_>,
    ) -> Result<Self, moddedmc_api::RegistrationError> {
        let saved = moddedmc_api::saved_data::require()
            .map_err(|_| moddedmc_api::RegistrationError::InvalidDefinition)?;
        saved.register(reg, "player_search_preferences").map(Self)
    }

    fn read(self, world: moddedmc_api::content::World<'_>) -> Option<Vec<u8>> {
        let bytes = moddedmc_api::saved_data::require()
            .ok()?
            .read(&world, self.0)
            .unwrap_or_default();
        bytes.len().is_multiple_of(16).then_some(bytes)
    }

    pub fn enabled(self, world: moddedmc_api::content::World<'_>, uuid: [u8; 16]) -> bool {
        self.read(world)
            .is_some_and(|raw| !raw.as_chunks::<16>().0.contains(&uuid))
    }

    pub fn toggle(self, world: moddedmc_api::content::World<'_>, uuid: [u8; 16]) -> Option<()> {
        // Both mods already authorize the owning screen callback before issuing this edit.
        static WRITER: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let _writer = WRITER.lock().ok()?;
        let mut raw = self.read(world)?;
        if let Some(index) = raw
            .as_chunks::<16>()
            .0
            .iter()
            .position(|entry| *entry == uuid)
        {
            raw.drain(index * 16..(index + 1) * 16);
        } else {
            raw.extend_from_slice(&uuid);
        }
        moddedmc_api::saved_data::require()
            .ok()?
            .write(&world, self.0, &raw)
            .then_some(())
    }
}

/// Build the released NBT SettingsData compound. The host (which owns the
/// actual save) is responsible for writing its SNBT representation and
/// publishing the new template. No storage inventory or wrapper is exported.
pub fn encode_settings_export(
    template: &Template,
    context: MainSettingsContext,
    search_phrase: &str,
) -> Option<Vec<u8>> {
    let mut categories = Compound::new();
    if let Some(memory) = &template.memory {
        categories.insert("memory".into(), Value::Compound(export_memory(memory)?));
    }
    if let Some(selection) = &template.no_sort {
        let mut sorted = selection.slots.clone();
        sorted.sort_unstable();
        sorted.dedup();
        let selected = sorted
            .into_iter()
            .map(export_slot)
            .collect::<Option<Vec<_>>>()?;
        categories.insert(
            "no_sort".into(),
            Value::Compound(Compound::from([
                ("color".into(), Value::String(selection.color.name().into())),
                ("selectedSlots".into(), Value::List(selected)),
            ])),
        );
    }
    if let Some(display) = &template.item_display {
        categories.insert(
            "item_display".into(),
            Value::Compound(export_display(display)?),
        );
    }
    if categories.is_empty() || !SearchSettings::valid(search_phrase) {
        return None;
    }
    let raw = fastnbt::to_bytes(&Compound::from([
        ("categories".into(), Value::Compound(categories)),
        (
            "mainSettingsContext".into(),
            Value::String(context.wire().into()),
        ),
        ("searchPhrase".into(), Value::String(search_phrase.into())),
    ]))
    .ok()?;
    (raw.len() <= 256 * 1024).then_some(raw)
}

/// Produce quoted, deterministic SNBT for the bounded native datapack parser.
/// Compound keys and string values are escaped independently.
pub fn encode_settings_snbt(
    template: &Template,
    context: MainSettingsContext,
    search_phrase: &str,
) -> Option<String> {
    let raw = encode_settings_export(template, context, search_phrase)?;
    let root = Value::Compound(fastnbt::from_bytes(&raw).ok()?);
    let mut text = String::new();
    emit_snbt(&root, &mut text, 0)?;
    Some(text)
}

fn write_quoted(text: &str, out: &mut String) -> Option<()> {
    if text.chars().any(char::is_control) {
        return None;
    }
    out.push('"');
    for ch in text.chars() {
        if matches!(ch, '"' | '\\') {
            out.push('\\');
        }
        out.push(ch);
    }
    out.push('"');
    Some(())
}

fn emit_snbt(value: &Value, out: &mut String, depth: u8) -> Option<()> {
    use std::fmt::Write;
    if depth > 24 || out.len() >= moddedmc_api::abi::MAX_RESOURCE_SNBT_BYTES {
        return None;
    }
    let separator = |out: &mut String, index| {
        if index != 0 {
            out.push(',');
        }
    };
    match value {
        Value::Byte(value) => write!(out, "{value}b").ok()?,
        Value::Short(value) => write!(out, "{value}s").ok()?,
        Value::Int(value) => write!(out, "{value}").ok()?,
        Value::Long(value) => write!(out, "{value}L").ok()?,
        Value::Float(value) if value.is_finite() => write!(out, "{value:?}f").ok()?,
        Value::Double(value) if value.is_finite() => write!(out, "{value:?}d").ok()?,
        Value::Float(_) | Value::Double(_) => return None,
        Value::String(value) => write_quoted(value, out)?,
        Value::List(values) => {
            out.push('[');
            for (index, entry) in values.iter().enumerate() {
                separator(out, index);
                emit_snbt(entry, out, depth + 1)?;
            }
            out.push(']');
        }
        Value::Compound(values) => {
            let ordered = values.iter().collect::<BTreeMap<_, _>>();
            out.push('{');
            for (index, (key, entry)) in ordered.into_iter().enumerate() {
                separator(out, index);
                write_quoted(key, out)?;
                out.push(':');
                emit_snbt(entry, out, depth + 1)?;
            }
            out.push('}');
        }
        Value::ByteArray(values) => {
            out.push_str("[B;");
            for (index, value) in values.iter().enumerate() {
                separator(out, index);
                write!(out, "{value}b").ok()?;
            }
            out.push(']');
        }
        Value::IntArray(values) => {
            out.push_str("[I;");
            for (index, value) in values.iter().enumerate() {
                separator(out, index);
                write!(out, "{value}").ok()?;
            }
            out.push(']');
        }
        Value::LongArray(values) => {
            out.push_str("[L;");
            for (index, value) in values.iter().enumerate() {
                separator(out, index);
                write!(out, "{value}L").ok()?;
            }
            out.push(']');
        }
    }
    (out.len() <= moddedmc_api::abi::MAX_RESOURCE_SNBT_BYTES).then_some(())
}

fn export_slot(index: usize) -> Option<Value> {
    (index < MAX_SLOTS).then_some(Value::Int(index as i32))
}

fn export_dye(color: u8) -> Option<Value> {
    Some(Value::String(
        DYE_NAMES.get(usize::from(color))?.to_string(),
    ))
}

fn export_memory(memory: &Memory) -> Option<Compound> {
    let mut items = Compound::new();
    let mut stacks = Compound::new();
    for (&index, sample) in &memory.samples {
        export_slot(index)?;
        if !valid_id(&sample.id) {
            return None;
        }
        if memory.ignore_components {
            items.insert(index.to_string(), Value::String(sample.id.clone()));
            continue;
        }
        let mut stack: Compound = fastnbt::from_bytes(&sample.raw).ok()?;
        if id(&stack) != Some(sample.id.as_str()) {
            return None;
        }
        if let Some(components) = stack.get("components") {
            let components = compound(components)?;
            if components.keys().any(|key| {
                matches!(
                    key.as_str(),
                    "minecraft:container"
                        | "minecraft:bundle_contents"
                        | "minecraft:block_entity_data"
                        | "minecraft:entity_data"
                )
            }) || components.get("minecraft:custom_data").is_some_and(|data| {
                compound(data).is_none_or(|custom| {
                    custom.contains_key("moddedmc:data")
                        || custom.contains_key("pumpkin:portable_block_entity")
                })
            }) {
                return None;
            }
        }
        stack.retain(|key, _| matches!(key.as_str(), "id" | "components"));
        stack.insert("count".into(), Value::Int(1));
        stacks.insert(index.to_string(), Value::Compound(stack));
    }
    Some(Compound::from([
        (
            "ignoreNbt".into(),
            Value::Byte(i8::from(memory.ignore_components)),
        ),
        ("slotFilterItems".into(), Value::Compound(items)),
        ("slotFilterStacks".into(), Value::Compound(stacks)),
    ]))
}

fn export_display(display: &ItemDisplay) -> Option<Compound> {
    let mut indices = Vec::new();
    let mut rotations = Compound::new();
    let mut depths = Compound::new();
    for &DisplaySlot {
        index,
        rotation,
        depth,
    } in &display.slots
    {
        let name = index.to_string();
        if rotation >= 360
            || !(-16..=16).contains(&depth)
            || rotations
                .insert(name.clone(), Value::Int(i32::from(rotation)))
                .is_some()
        {
            return None;
        }
        indices.push(export_slot(index)?);
        depths.insert(name, Value::Int(i32::from(depth)));
    }
    let side = match display.side {
        DisplaySide::Front => "front",
        DisplaySide::Left => "left",
        DisplaySide::Right => "right",
    };
    Some(Compound::from([
        ("color".into(), export_dye(display.color)?),
        ("slotIndexes".into(), Value::List(indices)),
        ("slotRotations".into(), Value::Compound(rotations)),
        ("slotZOffsets".into(), Value::Compound(depths)),
        ("displaySide".into(), Value::String(side.into())),
    ]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_exact_selected_templates_keep_authored_components() {
        let raw = fastnbt::to_bytes(&fastnbt::nbt!({
            "id": "minecraft:paper",
            "count": 19i32,
            "components": { "minecraft:custom_name": "Shelf notes" },
        }))
        .unwrap();
        let simple = Memory::from_settings_samples(true, [(7, raw.clone())]).unwrap();
        let exact = Memory::from_settings_samples(false, [(7, raw.clone())]).unwrap();
        let simple: Compound = fastnbt::from_bytes(&simple.samples[&7].raw).unwrap();
        let exact: Compound = fastnbt::from_bytes(&exact.samples[&7].raw).unwrap();
        assert_eq!(simple.get("count"), Some(&Value::Int(1)));
        assert_eq!(exact.get("count"), Some(&Value::Int(1)));
        assert!(!simple.contains_key("components"));
        assert!(exact.contains_key("components"));
        assert!(Memory::from_settings_samples(true, [(7, raw.clone()), (7, raw)]).is_none());
    }

    #[test]
    fn export_snbt_quotes_namespaced_keys_and_escapes_memory_strings() {
        let fields = Compound::from([
            ("id".into(), Value::String("minecraft:paper".into())),
            (
                "components".into(),
                Value::Compound(Compound::from([(
                    "minecraft:custom_name".into(),
                    Value::String(r#"Mine "west"\upper"#.into()),
                )])),
            ),
        ]);
        let template = Template {
            memory: Some(Memory {
                ignore_components: false,
                samples: BTreeMap::from([(
                    2,
                    Sample {
                        id: "minecraft:paper".into(),
                        raw: fastnbt::to_bytes(&fields).unwrap(),
                    },
                )]),
            }),
            no_sort: None,
            item_display: None,
        };
        let output = encode_settings_snbt(&template, MainSettingsContext::Container, "").unwrap();
        assert_eq!(
            output,
            r#"{"categories":{"memory":{"ignoreNbt":0b,"slotFilterItems":{},"slotFilterStacks":{"2":{"components":{"minecraft:custom_name":"Mine \"west\"\\upper"},"count":1,"id":"minecraft:paper"}}}},"mainSettingsContext":"container","searchPhrase":""}"#
        );
        let mut output = String::new();
        assert!(emit_snbt(&Value::String("\n".into()), &mut output, 0).is_none());
        assert!(emit_snbt(&Value::Double(f64::NAN), &mut output, 0).is_none());
    }

    #[test]
    fn exports_only_settings_and_round_trips_component_memory_and_display() {
        let exact = Compound::from([
            ("id".into(), Value::String("minecraft:paper".into())),
            ("count".into(), Value::Int(1)),
            (
                "components".into(),
                Value::Compound(Compound::from([(
                    "minecraft:custom_name".into(),
                    Value::String("Mine note".into()),
                )])),
            ),
        ]);
        let template = Template {
            memory: Some(Memory {
                ignore_components: false,
                samples: BTreeMap::from([(
                    2,
                    Sample {
                        id: "minecraft:paper".into(),
                        raw: fastnbt::to_bytes(&exact).unwrap(),
                    },
                )]),
            }),
            no_sort: Some(NoSort {
                slots: vec![3, 7],
                color: NoSortColor::Lime,
            }),
            item_display: Some(ItemDisplay {
                color: 14,
                slots: vec![DisplaySlot {
                    index: 7,
                    rotation: 315,
                    depth: -4,
                }],
                side: DisplaySide::Right,
            }),
        };
        let raw =
            encode_settings_export(&template, MainSettingsContext::Container, "quarry").unwrap();
        let data: Compound = fastnbt::from_bytes(&raw).unwrap();
        assert_eq!(data.len(), 3);
        assert_eq!(
            data["mainSettingsContext"],
            Value::String("container".into())
        );
        assert_eq!(data["searchPhrase"], Value::String("quarry".into()));
        let fields = compound(&data["categories"]).unwrap();
        assert_eq!(
            compound(&fields["no_sort"]).unwrap()["color"],
            Value::String("lime".into())
        );
        let decoded = decode(&raw).unwrap();
        assert_eq!(decoded.no_sort, template.no_sort);
        assert_eq!(decoded.item_display, template.item_display);
        let decoded = decoded.memory.unwrap();
        assert!(!decoded.ignore_components);
        assert_eq!(decoded.samples.len(), 1);
        assert_eq!(
            fastnbt::from_bytes::<Compound>(&decoded.samples[&2].raw).unwrap(),
            exact
        );
    }

    #[test]
    fn no_sort_sample_preserves_cargo_but_removes_its_transient_style_when_cleared() {
        let source = fastnbt::to_bytes(&fastnbt::nbt!({
            "id": "minecraft:iron_ingot",
            "count": 7i32,
            "components": { "minecraft:custom_data": { "NoSortCargo": 74i32 } },
        }))
        .unwrap();
        let styled = no_sort_sample(&source, Some(NoSortColor::Blue), SlotImage::Item).unwrap();
        let stack: Compound = fastnbt::from_bytes(&styled).unwrap();
        let components = compound(&stack["components"]).unwrap();
        let custom = compound(&components["minecraft:custom_data"]).unwrap();
        let view = compound(&custom["moddedmc:managed_slot_style"]).unwrap();
        assert_eq!(view["dye"], Value::Int(11));
        assert_eq!(view["alpha"], Value::Int(80));
        assert_eq!(view["sample_only"], Value::Byte(0));
        assert_eq!(custom["NoSortCargo"], Value::Int(74));
        let reset = no_sort_sample(&styled, None, SlotImage::Item).unwrap();
        assert_eq!(
            fastnbt::from_bytes::<Compound>(&reset).unwrap(),
            fastnbt::from_bytes::<Compound>(&source).unwrap()
        );
    }

    #[test]
    fn same_selected_slots_with_different_dyes_are_distinct_presets() {
        let template = |color| Template {
            memory: None,
            no_sort: Some(NoSort {
                slots: vec![0, 8],
                color,
            }),
            item_display: None,
        };
        let lime = template(NoSortColor::default());
        let blue = template(NoSortColor::Blue);
        let round_trip = |preset| {
            decode(&encode_settings_export(preset, MainSettingsContext::Player, "").unwrap())
                .unwrap()
        };
        assert_eq!(round_trip(&lime), lime);
        assert_eq!(round_trip(&blue), blue);
        assert_ne!(round_trip(&lime), round_trip(&blue));
        assert_eq!(NoSortColor::default(), NoSortColor::Lime);
        assert_eq!(NoSortColor::Lime.cycle(false), NoSortColor::Pink);
        assert_eq!(NoSortColor::Lime.cycle(true), NoSortColor::Yellow);
        assert_eq!(NoSortColor::Black.cycle(false), NoSortColor::White);
        assert_eq!(NoSortColor::White.cycle(true), NoSortColor::Black);
    }

    #[test]
    fn component_memory_wont_export_a_live_portable_binding() {
        let raw = fastnbt::to_bytes(&Compound::from([
            (
                "id".into(),
                Value::String("sophisticatedbackpacks:backpack".into()),
            ),
            (
                "components".into(),
                Value::Compound(Compound::from([(
                    "minecraft:custom_data".into(),
                    Value::Compound(Compound::from([(
                        "moddedmc:data".into(),
                        Value::ByteArray(fastnbt::ByteArray::new(vec![1])),
                    )])),
                )])),
            ),
        ]))
        .unwrap();
        let mut template = Template {
            memory: Some(Memory {
                ignore_components: false,
                samples: BTreeMap::from([(
                    0,
                    Sample {
                        id: "sophisticatedbackpacks:backpack".into(),
                        raw,
                    },
                )]),
            }),
            no_sort: None,
            item_display: None,
        };
        assert!(encode_settings_export(&template, MainSettingsContext::Player, "").is_none());

        // Item-only memory carries only its registry identifier.
        template.memory.as_mut().unwrap().ignore_components = true;
        let raw = encode_settings_export(&template, MainSettingsContext::Player, "").unwrap();
        let decoded = decode(&raw).unwrap().memory.unwrap();
        let sample: Compound = fastnbt::from_bytes(&decoded.samples[&0].raw).unwrap();
        assert!(!sample.contains_key("components"));
    }

    #[test]
    fn display_only_is_a_template_and_keeps_release_order_depth_and_color() {
        let atom = |s: &str| Value::String(s.into());
        let mut display = Compound::from([
            ("color".into(), atom("yellow")),
            (
                "slotIndexes".into(),
                Value::IntArray(fastnbt::IntArray::new(vec![99, 2, 2, 0])),
            ),
            (
                "slotRotations".into(),
                Value::Compound(Compound::from([("2".into(), Value::Int(-45))])),
            ),
            (
                "slotZOffsets".into(),
                Value::Compound(Compound::from([("2".into(), Value::Int(4))])),
            ),
            ("displaySide".into(), atom("right")),
        ]);
        let expected = item_display(&display).unwrap();
        assert_eq!(expected.color, 4);
        assert_eq!(expected.side, DisplaySide::Right);
        assert_eq!(
            expected
                .slots
                .iter()
                .map(|slot| slot.index)
                .collect::<Vec<_>>(),
            [99, 2, 0]
        );
        assert_eq!(
            expected.slots[1],
            DisplaySlot {
                index: 2,
                rotation: 315,
                depth: 4
            }
        );
        let raw = fastnbt::to_bytes(&Compound::from([
            ("mainSettingsContext".into(), atom("container")),
            ("searchPhrase".into(), atom("")),
            (
                "categories".into(),
                Value::Compound(Compound::from([(
                    "item_display".into(),
                    Value::Compound(display.clone()),
                )])),
            ),
        ]))
        .unwrap();
        let template = decode(&raw).unwrap();
        assert!(!template.has_slot_settings());
        assert_eq!(template.item_display, Some(expected));
        display.insert("displaySide".into(), atom("not-a-side"));
        assert!(item_display(&display).is_none());
    }

    #[test]
    fn decodes_released_names_and_keeps_exact_and_item_memory_distinct() {
        let mut contents = Compound::from([
            (
                "mainSettingsContext".into(),
                Value::String("container".into()),
            ),
            ("searchPhrase".into(), Value::String(String::new())),
        ]);
        let item_map = Compound::from([("4".into(), Value::String("minecraft:diamond".into()))]);
        let exact_map = Compound::from([(
            "1".into(),
            Value::Compound(Compound::from([
                ("id".into(), Value::String("minecraft:iron_ingot".into())),
                ("components".into(), Value::Compound(Compound::new())),
            ])),
        )]);
        for flag in [0, 1] {
            contents.insert(
                "categories".into(),
                Value::Compound(Compound::from([(
                    "memory".into(),
                    Value::Compound(Compound::from([
                        ("ignoreNbt".into(), Value::Byte(flag)),
                        ("slotFilterItems".into(), Value::Compound(item_map.clone())),
                        (
                            "slotFilterStacks".into(),
                            Value::Compound(exact_map.clone()),
                        ),
                    ])),
                )])),
            );
            let parsed = decode(&fastnbt::to_bytes(&contents).unwrap()).unwrap();
            assert!(parsed.no_sort.is_none());
            let memory = parsed.memory.unwrap();
            let (index, id) = if flag == 0 {
                (1, "minecraft:iron_ingot")
            } else {
                (4, "minecraft:diamond")
            };
            assert_eq!(memory.samples.len(), 1);
            assert_eq!(memory.samples[&index].id, id);
            assert_eq!(memory.ignore_components, flag == 1);
        }
        assert_eq!(
            label("pack:sophisticated_settingstemplates/work/mine_route.snbt").as_deref(),
            Some("pack: Work/Mine Route")
        );
        assert!(label("pack:recipe/mine_route.snbt").is_none());
        assert_eq!(
            preview_title("pack: Work/Mine Route"),
            "Datapack: Mine Route"
        );
        assert_eq!(
            preview_title("pack: Work/Longest Recipe Template Name"),
            "Datapack: Longest Reci...",
        );
    }
}
