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
    pub no_sort: Option<Vec<usize>>,
    pub item_display: Option<ItemDisplay>,
}

impl Template {
    pub fn has_slot_settings(&self) -> bool {
        self.memory.is_some() || self.no_sort.is_some()
    }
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
    BOOK.current(resources, |resources| {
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

fn dye(value: &Value) -> Option<u8> {
    let Value::String(name) = value else {
        return None;
    };
    [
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
    ]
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

fn no_sort(data: &Compound) -> Option<Vec<usize>> {
    dye(data.get("color")?)?;
    let mut selected: Vec<_> = integers(data.get("selectedSlots")?)?
        .into_iter()
        .filter_map(|slot| usize::try_from(slot).ok().filter(|&slot| slot < MAX_SLOTS))
        .collect();
    selected.sort_unstable();
    selected.dedup();
    Some(selected)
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

#[cfg(test)]
mod tests {
    use super::*;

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
