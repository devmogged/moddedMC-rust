//! Processing patterns in the Refined Storage v3.2.1 `ProcessingPatternState`
//! shape: nine ingredients, each an input with its allowed alternative tag ids,
//! and nine outputs. Fluid resources are not supported and fail closed.

use crate::stack::Stack;
use fastnbt::{ByteArray, Value};
use moddedmc_api::{Pos, content::World, tags::Tags};
use std::collections::HashMap;

type Compound = HashMap<String, Value>;
/// Version 1 is the 1.12.4 named-slot encoding, still read so patterns encoded
/// before keep working.
const VERSION: i32 = 2;
const SLOTS: usize = 9;
const MAX_PATTERN_BYTES: usize = moddedmc_api::interaction::MAX_STACK_DATA;
const EDITOR_KEY: &str = "refinedstorage_processing_editor";
/// An item belongs to far fewer tags; bounds what a saved pattern can hold.
const MAX_ALTERNATIVES: usize = 64;

#[derive(Clone, Debug)]
pub struct ProcessingPattern {
    pub inputs: [Option<Stack>; SLOTS],
    /// `ProcessingIngredient.allowedAlternativeIds`, sorted: item tags of the
    /// input whose members may stand in for it.
    pub alternatives: [Vec<String>; SLOTS],
    pub outputs: [Option<Stack>; SLOTS],
}

impl Default for ProcessingPattern {
    fn default() -> Self {
        Self {
            inputs: std::array::from_fn(|_| None),
            alternatives: std::array::from_fn(|_| Vec::new()),
            outputs: std::array::from_fn(|_| None),
        }
    }
}

fn item_fields(stack: &Stack) -> Option<Compound> {
    let mut fields = stack.key.clone();
    fields.insert("count".into(), Value::Int(i32::try_from(stack.count).ok()?));
    Some(fields)
}

fn decode_item(value: &Value) -> Option<Stack> {
    let Value::Compound(fields) = value else {
        return None;
    };
    Stack::parse(&fastnbt::to_bytes(fields).ok()?)
}

/// An empty compound is an empty slot.
pub(crate) fn encode_slot(slot: Option<&Stack>) -> Option<Value> {
    match slot {
        Some(item) => item_fields(item).map(Value::Compound),
        None => Some(Value::Compound(Compound::new())),
    }
}

pub(crate) fn decode_slot(value: &Value) -> Option<Option<Stack>> {
    match value {
        Value::Compound(fields) if fields.is_empty() => Some(None),
        value => decode_item(value).map(Some),
    }
}

fn encode_ids(ids: &[String]) -> Value {
    Value::List(ids.iter().cloned().map(Value::String).collect())
}

fn decode_ids(value: &Value) -> Option<Vec<String>> {
    let Value::List(entries) = value else {
        return None;
    };
    if entries.len() > MAX_ALTERNATIVES {
        return None;
    }
    let mut ids = entries
        .iter()
        .map(|entry| match entry {
            Value::String(id) if id.contains(':') => Some(id.clone()),
            _ => None,
        })
        .collect::<Option<Vec<_>>>()?;
    ids.sort();
    ids.dedup();
    Some(ids)
}

fn decode_list<T>(value: &Value, decode: impl Fn(&Value) -> Option<T>) -> Option<[T; SLOTS]> {
    let Value::List(entries) = value else {
        return None;
    };
    if entries.len() != SLOTS {
        return None;
    }
    entries
        .iter()
        .map(decode)
        .collect::<Option<Vec<_>>>()?
        .try_into()
        .ok()
}

impl ProcessingPattern {
    pub fn valid(&self) -> bool {
        self.outputs.iter().any(Option::is_some)
            && self.inputs.iter().flatten().all(|item| item.count > 0)
            && self.outputs.iter().flatten().all(|item| item.count > 0)
            && self
                .inputs
                .iter()
                .zip(&self.alternatives)
                .all(|(input, ids)| input.is_some() || ids.is_empty())
            && self
                .inputs
                .iter()
                .flatten()
                .chain(self.outputs.iter().flatten())
                .all(|item| item.id != "refinedstorage:pattern")
    }

    /// Version, Processing, `ingredients` (input and allowedAlternativeIds,
    /// the ids left out when there are none) and `outputs`, nine entries each.
    pub fn item_data(&self) -> Option<Vec<u8>> {
        if !self.valid() {
            return None;
        }
        let ingredients = self
            .inputs
            .iter()
            .zip(&self.alternatives)
            .map(|(input, ids)| {
                let Some(input) = input else {
                    return Some(Value::Compound(Compound::new()));
                };
                let mut fields =
                    Compound::from([("input".into(), Value::Compound(item_fields(input)?))]);
                if !ids.is_empty() {
                    fields.insert("allowedAlternativeIds".into(), encode_ids(ids));
                }
                Some(Value::Compound(fields))
            })
            .collect::<Option<Vec<_>>>()?;
        let outputs = self
            .outputs
            .iter()
            .map(|output| encode_slot(output.as_ref()))
            .collect::<Option<Vec<_>>>()?;
        let fields = Compound::from([
            ("Version".into(), Value::Int(VERSION)),
            ("Processing".into(), Value::Byte(1)),
            ("ingredients".into(), Value::List(ingredients)),
            ("outputs".into(), Value::List(outputs)),
        ]);
        let data = fastnbt::to_bytes(&fields).ok()?;
        (data.len() <= MAX_PATTERN_BYTES).then_some(data)
    }

    pub fn from_item_data(data: &[u8]) -> Option<Self> {
        if data.is_empty() || data.len() > MAX_PATTERN_BYTES {
            return None;
        }
        let fields: Compound = fastnbt::from_bytes(data).ok()?;
        if fields.get("Processing") != Some(&Value::Byte(1)) {
            return None;
        }
        let pattern = match fields.get("Version") {
            Some(Value::Int(1)) => Self::from_named_slots(&fields)?,
            Some(Value::Int(VERSION)) => {
                // No fluid resources: refuse unknown fields rather than drop them.
                if fields.len() != 4 {
                    return None;
                }
                let mut pattern = Self::default();
                let ingredients = decode_list(fields.get("ingredients")?, |value| {
                    let Value::Compound(ingredient) = value else {
                        return None;
                    };
                    if ingredient.is_empty() {
                        return Some((None, Vec::new()));
                    }
                    let ids = match ingredient.get("allowedAlternativeIds") {
                        Some(ids) => decode_ids(ids)?,
                        None => Vec::new(),
                    };
                    if ingredient.len()
                        != 1 + usize::from(ingredient.contains_key("allowedAlternativeIds"))
                    {
                        return None;
                    }
                    Some((Some(decode_item(ingredient.get("input")?)?), ids))
                })?;
                for (index, (input, ids)) in ingredients.into_iter().enumerate() {
                    pattern.inputs[index] = input;
                    pattern.alternatives[index] = ids;
                }
                pattern.outputs = decode_list(fields.get("outputs")?, decode_slot)?;
                pattern
            }
            _ => return None,
        };
        pattern.valid().then_some(pattern)
    }

    /// The 1.12.4 encoding: Input_0..8 and Output_0..8 plus an Exact flag,
    /// which v3.2.1 replaced with per-ingredient alternatives.
    fn from_named_slots(fields: &Compound) -> Option<Self> {
        for key in fields.keys() {
            let matrix_slot = |prefix: &str| {
                key.strip_prefix(prefix)
                    .and_then(|index| index.parse::<usize>().ok())
                    .is_some_and(|index| index < SLOTS)
            };
            if key != "Version"
                && key != "Processing"
                && key != "Exact"
                && !matrix_slot("Input_")
                && !matrix_slot("Output_")
            {
                return None;
            }
        }
        let mut pattern = Self::default();
        for index in 0..SLOTS {
            pattern.inputs[index] = match fields.get(&format!("Input_{index}")) {
                Some(value) => Some(decode_item(value)?),
                None => None,
            };
            pattern.outputs[index] = match fields.get(&format!("Output_{index}")) {
                Some(value) => Some(decode_item(value)?),
                None => None,
            };
        }
        Some(pattern)
    }

    /// `ProcessingIngredient.calculateInputsIncludingAlternatives`: the input,
    /// then every member of its tags that the ingredient allows, without repeats.
    pub fn ingredient_inputs(&self, index: usize, tags: Option<Tags>) -> Vec<Stack> {
        let Some(input) = self.inputs.get(index).and_then(Option::as_ref) else {
            return Vec::new();
        };
        let mut inputs = vec![input.clone()];
        let allowed = &self.alternatives[index];
        let Some(tags) = tags.filter(|_| !allowed.is_empty()) else {
            return inputs;
        };
        for tag in tags.memberships("item", &input.id).unwrap_or_default() {
            if allowed.binary_search(&tag).is_err() {
                continue;
            }
            for id in tags.values("item", &tag).unwrap_or_default() {
                if let Some(member) = Stack::of(&id)
                    && !inputs.iter().any(|input| input.same_item(&member))
                {
                    inputs.push(member);
                }
            }
        }
        inputs
    }

    pub fn item_stack(&self) -> Option<Vec<u8>> {
        let data = self.item_data()?;
        let fields = Compound::from([
            ("id".into(), Value::String("refinedstorage:pattern".into())),
            ("count".into(), Value::Int(1)),
            (
                "components".into(),
                Value::Compound(Compound::from([(
                    "minecraft:custom_data".into(),
                    Value::Compound(Compound::from([(
                        "moddedmc:data".into(),
                        Value::ByteArray(ByteArray::new(
                            data.iter().map(|value| *value as i8).collect(),
                        )),
                    )])),
                )])),
            ),
        ]);
        fastnbt::to_bytes(&fields).ok()
    }

    #[cfg(test)]
    pub fn from_stack(stack: &Stack) -> Option<Self> {
        if stack.id != "refinedstorage:pattern" || stack.count != 1 {
            return None;
        }
        let Value::Compound(components) = stack.key.get("components")? else {
            return None;
        };
        let Value::Compound(custom) = components.get("minecraft:custom_data")? else {
            return None;
        };
        let Value::ByteArray(bytes) = custom.get("moddedmc:data")? else {
            return None;
        };
        Self::from_item_data(&bytes.iter().map(|value| *value as u8).collect::<Vec<_>>())
    }

    pub fn same_pattern(&self, other: &Self) -> bool {
        let same = |a: &Option<Stack>, b: &Option<Stack>| match (a, b) {
            (None, None) => true,
            (Some(a), Some(b)) => a.same_item(b) && a.count == b.count,
            _ => false,
        };
        self.alternatives == other.alternatives
            && self
                .inputs
                .iter()
                .zip(&other.inputs)
                .all(|(a, b)| same(a, b))
            && self
                .outputs
                .iter()
                .zip(&other.outputs)
                .all(|(a, b)| same(a, b))
    }
}

#[derive(Clone, Debug, Default)]
pub struct Editor {
    pub enabled: bool,
    pub pattern: ProcessingPattern,
    /// The input whose alternatives the Grid shows, as `AlternativesScreen` does.
    pub selected: Option<usize>,
}

impl Editor {
    /// Source ghost-slot click: a held stack is copied with its count, an empty hand clears.
    /// A changed input forgets its alternatives, as `setSilently` does.
    pub fn set(&mut self, output: bool, index: usize, item: Option<&Stack>) -> bool {
        let item = match item {
            None => None,
            Some(item) if item.id == "refinedstorage:pattern" || item.count == 0 => return false,
            Some(item) => match item
                .with_count(item.count)
                .and_then(|raw| Stack::parse(&raw))
            {
                Some(item) => Some(item),
                None => return false,
            },
        };
        let slots = if output {
            &mut self.pattern.outputs
        } else {
            &mut self.pattern.inputs
        };
        let Some(cell) = slots.get_mut(index) else {
            return false;
        };
        *cell = item;
        if !output {
            self.pattern.alternatives[index].clear();
            if self.pattern.inputs[index].is_none() && self.selected == Some(index) {
                self.selected = None;
            }
        }
        true
    }
    pub fn clear_inputs(&mut self) {
        self.pattern.inputs.fill(None);
        self.pattern.alternatives.iter_mut().for_each(Vec::clear);
        self.selected = None;
    }
    pub fn clear_outputs(&mut self) {
        self.pattern.outputs.fill(None);
    }
    /// Steps through the filled inputs, then back to none.
    pub fn select_next(&mut self) {
        let start = self.selected.map_or(0, |index| index + 1);
        self.selected = (start..SLOTS).find(|&index| self.pattern.inputs[index].is_some());
    }
    /// Allows or disallows `tag` for the selected input.
    pub fn toggle_alternative(&mut self, tag: &str) -> bool {
        let Some(index) = self.selected else {
            return false;
        };
        let ids = &mut self.pattern.alternatives[index];
        match ids.binary_search_by(|id| id.as_str().cmp(tag)) {
            Ok(at) => {
                ids.remove(at);
            }
            Err(_) if ids.len() >= MAX_ALTERNATIVES => return false,
            Err(at) => ids.insert(at, tag.to_owned()),
        }
        true
    }
    pub fn encode(&self, root: &mut Compound) -> Option<()> {
        let slots = |slots: &[Option<Stack>; SLOTS]| {
            slots
                .iter()
                .map(|slot| encode_slot(slot.as_ref()))
                .collect::<Option<Vec<_>>>()
                .map(Value::List)
        };
        let mut saved = Compound::from([
            ("version".into(), Value::Int(2)),
            ("enabled".into(), Value::Byte(i8::from(self.enabled))),
            ("inputs".into(), slots(&self.pattern.inputs)?),
            ("outputs".into(), slots(&self.pattern.outputs)?),
            (
                "alternatives".into(),
                Value::List(
                    self.pattern
                        .alternatives
                        .iter()
                        .map(|ids| encode_ids(ids))
                        .collect(),
                ),
            ),
        ]);
        if let Some(index) = self.selected {
            saved.insert("selected".into(), Value::Int(i32::try_from(index).ok()?));
        }
        root.insert(EDITOR_KEY.into(), Value::Compound(saved));
        Some(())
    }
    pub fn decode(root: &Compound) -> Option<Self> {
        let Some(value) = root.get(EDITOR_KEY) else {
            return Some(Self::default());
        };
        let Value::Compound(saved) = value else {
            return None;
        };
        let version = match saved.get("version") {
            Some(Value::Int(version @ (1 | 2))) => *version,
            _ => return None,
        };
        let enabled = match saved.get("enabled") {
            Some(Value::Byte(value)) => *value != 0,
            _ => return None,
        };
        let not_pattern = |value: &Value| {
            decode_slot(value).filter(|slot| {
                slot.as_ref()
                    .is_none_or(|item| item.id != "refinedstorage:pattern")
            })
        };
        let mut editor = Self {
            enabled,
            pattern: ProcessingPattern {
                inputs: decode_list(saved.get("inputs")?, not_pattern)?,
                outputs: decode_list(saved.get("outputs")?, not_pattern)?,
                ..ProcessingPattern::default()
            },
            selected: None,
        };
        // Version 1 saved the 1.12.4 Exact flag instead of alternatives.
        if version == 2 {
            editor.pattern.alternatives = decode_list(saved.get("alternatives")?, decode_ids)?;
            editor.selected = match saved.get("selected") {
                None => None,
                Some(Value::Int(index)) => Some(
                    usize::try_from(*index)
                        .ok()
                        .filter(|&index| index < SLOTS)?,
                ),
                _ => return None,
            };
        }
        Some(editor)
    }
}

pub fn load_editor(world: World<'_>, site: Pos) -> Option<Editor> {
    let snapshot = world.entity_snapshot(site)?;
    let root: Compound = fastnbt::from_bytes(&snapshot.nbt).ok()?;
    Editor::decode(&root)
}

pub fn update_editor<T>(
    world: World<'_>,
    site: Pos,
    mutate: impl FnOnce(&mut Editor) -> Option<T>,
) -> Option<T> {
    let snapshot = world.entity_snapshot(site)?;
    let mut root: Compound = fastnbt::from_bytes(&snapshot.nbt).ok()?;
    let mut editor = Editor::decode(&root)?;
    let result = mutate(&mut editor)?;
    editor.encode(&mut root)?;
    let bytes = fastnbt::to_bytes(&root).ok()?;
    world
        .compare_entity(site, &snapshot, &bytes)
        .then_some(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(id: &str, count: i32, damage: i32) -> Stack {
        Stack::parse(
            &fastnbt::to_bytes(&Compound::from([
                ("id".into(), Value::String(id.into())),
                ("count".into(), Value::Int(count)),
                (
                    "components".into(),
                    Value::Compound(Compound::from([(
                        "minecraft:damage".into(),
                        Value::Int(damage),
                    )])),
                ),
            ]))
            .unwrap(),
        )
        .unwrap()
    }

    #[test]
    fn plain_nine_by_nine_pattern_fits_and_roundtrips() {
        let mut pattern = ProcessingPattern::default();
        for index in 0..9 {
            pattern.inputs[index] = Stack::of("minecraft:cobblestone");
            pattern.outputs[index] = Stack::of("minecraft:smooth_stone");
        }
        pattern.alternatives[0] = vec!["minecraft:stone_crafting_materials".into()];
        let bytes = pattern.item_data().unwrap();
        let restored = ProcessingPattern::from_item_data(&bytes).unwrap();
        assert!(pattern.same_pattern(&restored));
        let stack = Stack::parse(&pattern.item_stack().unwrap()).unwrap();
        assert!(
            ProcessingPattern::from_stack(&stack)
                .unwrap()
                .same_pattern(&pattern)
        );
    }

    #[test]
    fn empty_outputs_and_unsupported_fields_fail_closed() {
        assert!(ProcessingPattern::default().item_data().is_none());
        let mut pattern = ProcessingPattern::default();
        pattern.outputs[0] = Some(item("minecraft:diamond", 4, 0));
        let mut fields: Compound = fastnbt::from_bytes(&pattern.item_data().unwrap()).unwrap();
        fields.insert("fluidOutputs".into(), Value::List(Vec::new()));
        assert!(ProcessingPattern::from_item_data(&fastnbt::to_bytes(&fields).unwrap()).is_none());
    }

    #[test]
    fn version_one_patterns_load_without_alternatives() {
        let fields = Compound::from([
            ("Version".into(), Value::Int(1)),
            ("Processing".into(), Value::Byte(1)),
            ("Exact".into(), Value::Byte(1)),
            (
                "Input_2".into(),
                Value::Compound(item_fields(&item("minecraft:iron_ingot", 2, 1)).unwrap()),
            ),
            (
                "Output_0".into(),
                Value::Compound(item_fields(&item("minecraft:iron_block", 1, 0)).unwrap()),
            ),
        ]);
        let pattern =
            ProcessingPattern::from_item_data(&fastnbt::to_bytes(&fields).unwrap()).unwrap();
        assert_eq!(pattern.inputs[2].as_ref().unwrap().count, 2);
        assert!(pattern.alternatives.iter().all(Vec::is_empty));
        let mut different = pattern.clone();
        different.inputs[2] = Some(item("minecraft:iron_ingot", 2, 2));
        assert!(!pattern.same_pattern(&different));
    }

    #[test]
    fn editor_persists_alternatives_and_forgets_them_when_the_input_changes() {
        let mut editor = Editor {
            enabled: true,
            ..Editor::default()
        };
        assert!(editor.set(false, 2, Some(&item("minecraft:oak_planks", 4, 0))));
        assert!(editor.set(true, 5, Some(&item("minecraft:stick", 2, 0))));
        editor.select_next();
        assert_eq!(editor.selected, Some(2));
        assert!(editor.toggle_alternative("minecraft:planks"));
        let mut root = Compound::from([("foreign".into(), Value::Int(55))]);
        editor.encode(&mut root).unwrap();
        let saved: Compound = fastnbt::from_bytes(&fastnbt::to_bytes(&root).unwrap()).unwrap();
        let mut restored = Editor::decode(&saved).unwrap();
        assert_eq!(saved.get("foreign"), Some(&Value::Int(55)));
        assert_eq!(restored.selected, Some(2));
        assert_eq!(restored.pattern.alternatives[2], ["minecraft:planks"]);
        assert!(restored.set(false, 2, Some(&item("minecraft:birch_planks", 4, 0))));
        assert!(restored.pattern.alternatives[2].is_empty());
        restored.select_next();
        assert_eq!(restored.selected, None);
    }
}
