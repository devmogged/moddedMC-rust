//! Processing patterns in the Refined Storage v3.2.1 `ProcessingPatternState`
//! shape. Its two scrolling matrices retain 81 positions each, including blank
//! positions and allowed ingredient tags. Fabric fluid amounts are in droplets.

mod amount;
pub(super) use amount::AmountSlot;

use crate::{Runtime, decorated, fluid_storage, stack::Stack};
use fastnbt::{ByteArray, Value};
use moddedmc_api::{Pos, content::World, tags::Tags};
use std::collections::HashMap;

type Compound = HashMap<String, Value>;
/// Version 1 is the 1.12.4 named-slot encoding, still read so patterns encoded
/// before keep working.
const VERSION: i32 = 2;
pub(super) const WINDOW: usize = 9;
const SLOTS: usize = 81;
const MAX_PATTERN_BYTES: usize = moddedmc_api::interaction::MAX_STACK_DATA;
const EDITOR_KEY: &str = "refinedstorage_processing_editor";
/// An item belongs to far fewer tags; bounds what a saved pattern can hold.
const MAX_ALTERNATIVES: usize = 64;
const FABRIC_FLUID_TYPE: &str = "refinedstorage:fluid";
const FABRIC_ITEM_TYPE: &str = "refinedstorage:item";
pub(crate) const DROPLETS_PER_MB: u64 = 81;

/// An exact ghost amount, distinct from the item used to display it.
#[derive(Clone, Debug)]
pub enum Sample {
    Item(Stack),
    Fluid {
        resource: fluid_storage::Resource,
        droplets: u64,
    },
}

impl Sample {
    pub(crate) fn item(&self) -> Option<&Stack> {
        match self {
            Self::Item(item) => Some(item),
            Self::Fluid { .. } => None,
        }
    }

    pub(crate) fn icon(&self, api: Runtime) -> Option<Stack> {
        match self {
            Self::Item(item) => Some(item.clone()),
            Self::Fluid { resource, droplets } => {
                let id =
                    fluid_storage::bucket_item(resource).unwrap_or("minecraft:glass_bottle".into());
                let icon = Stack::of(&id)?;
                let unit = if droplets.is_multiple_of(DROPLETS_PER_MB) {
                    format!("{} mB", droplets / DROPLETS_PER_MB)
                } else {
                    format!("{droplets} droplets")
                };
                let name = format!("{}: {unit}", resource.name(api));
                decorated(&icon, Some(&name), &[], false)
                    .as_deref()
                    .and_then(Stack::parse)
            }
        }
    }

    pub(crate) fn task_amount(&self) -> Option<(crate::autocrafting::Resource, u64)> {
        match self {
            Self::Item(item) => Some((
                crate::autocrafting::Resource::Item(item.clone()),
                u64::from(item.count),
            )),
            Self::Fluid { resource, droplets } if droplets.is_multiple_of(DROPLETS_PER_MB) => {
                Some((
                    crate::autocrafting::Resource::Fluid(resource.clone()),
                    droplets / DROPLETS_PER_MB,
                ))
            }
            Self::Fluid { .. } => None,
        }
    }

    fn valid(&self) -> bool {
        match self {
            Self::Item(item) => item.count > 0 && item.id != "refinedstorage:pattern",
            Self::Fluid { resource, droplets } => resource.valid() && *droplets > 0,
        }
    }
}

/// The bounded native source-fluid pair. Flowing aliases and components are
/// deliberately not alternative members of this ordinary processing route.
pub(crate) fn ordinary_fluid_alternate(
    resource: &fluid_storage::Resource,
) -> Option<fluid_storage::Resource> {
    if !resource.components.is_empty() {
        return None;
    }
    let alternate = match resource.id.as_str() {
        "minecraft:water" => "minecraft:lava",
        "minecraft:lava" => "minecraft:water",
        _ => return None,
    };
    Some(fluid_storage::Resource::vanilla(alternate))
}

fn ordinary_fluid_tag_members(ids: &[String]) -> bool {
    matches!(ids, [lava, water] if lava == "minecraft:lava" && water == "minecraft:water")
}

pub(crate) fn ordinary_fluid_tags(tags: Tags, resource: &fluid_storage::Resource) -> Vec<String> {
    if ordinary_fluid_alternate(resource).is_none() {
        return Vec::new();
    }
    tags.memberships("fluid", &resource.id)
        .unwrap_or_default()
        .into_iter()
        .filter(|tag| {
            tags.values("fluid", tag)
                .is_some_and(|ids| ordinary_fluid_tag_members(&ids))
        })
        .collect()
}

impl PartialEq for Sample {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Item(a), Self::Item(b)) => a.same_item(b) && a.count == b.count,
            (
                Self::Fluid {
                    resource: a,
                    droplets: a_count,
                },
                Self::Fluid {
                    resource: b,
                    droplets: b_count,
                },
            ) => a == b && a_count == b_count,
            _ => false,
        }
    }
}

#[derive(Clone, Debug)]
pub struct ProcessingPattern {
    pub inputs: Box<[Option<Sample>]>,
    /// `ProcessingIngredient.allowedAlternativeIds`, sorted: item tags of the
    /// input whose members may stand in for it.
    pub alternatives: Box<[Vec<String>]>,
    pub outputs: Box<[Option<Sample>]>,
}

impl Default for ProcessingPattern {
    fn default() -> Self {
        Self {
            inputs: vec![None; SLOTS].into_boxed_slice(),
            alternatives: vec![Vec::new(); SLOTS].into_boxed_slice(),
            outputs: vec![None; SLOTS].into_boxed_slice(),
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

fn encode_sample(slot: Option<&Sample>) -> Option<Value> {
    match slot {
        Some(Sample::Item(item)) => encode_slot(Some(item)),
        Some(Sample::Fluid { resource, droplets }) => {
            let fluid = Compound::from([
                ("type".into(), Value::String(FABRIC_FLUID_TYPE.into())),
                ("fluid".into(), Value::String(resource.id.clone())),
                (
                    "components".into(),
                    Value::Compound(resource.components.clone()),
                ),
            ]);
            Some(Value::Compound(Compound::from([
                ("resource".into(), Value::Compound(fluid)),
                ("amount".into(), Value::Long(i64::try_from(*droplets).ok()?)),
            ])))
        }
        None => encode_slot(None),
    }
}

fn decode_sample(value: &Value) -> Option<Option<Sample>> {
    let Value::Compound(fields) = value else {
        return None;
    };
    let Some(encoded) = fields.get("resource") else {
        return decode_slot(value).map(|slot| slot.map(Sample::Item));
    };
    let Value::Compound(resource) = encoded else {
        return None;
    };
    if fields.len() != 2
        || resource
            .keys()
            .any(|key| !matches!(key.as_str(), "type" | "fluid" | "item" | "components"))
    {
        return None;
    }
    let amount = match fields.get("amount")? {
        Value::Long(value) => u64::try_from(*value).ok()?,
        Value::Int(value) => u64::try_from(*value).ok()?,
        _ => return None,
    };
    if amount == 0 {
        return None;
    }
    let components = match resource.get("components") {
        None => Compound::new(),
        Some(Value::Compound(components)) => components.clone(),
        _ => return None,
    };
    let Value::String(kind) = resource.get("type")? else {
        return None;
    };
    let sample = match kind.as_str() {
        FABRIC_FLUID_TYPE if !resource.contains_key("item") => {
            let Value::String(id) = resource.get("fluid")? else {
                return None;
            };
            Sample::Fluid {
                resource: fluid_storage::Resource {
                    id: id.clone(),
                    components,
                },
                droplets: amount,
            }
        }
        FABRIC_ITEM_TYPE if !resource.contains_key("fluid") => {
            let Value::String(id) = resource.get("item")? else {
                return None;
            };
            let fields = Compound::from([
                ("id".into(), Value::String(id.clone())),
                ("count".into(), Value::Int(i32::try_from(amount).ok()?)),
                ("components".into(), Value::Compound(components)),
            ]);
            Sample::Item(Stack::parse(&fastnbt::to_bytes(&fields).ok()?)?)
        }
        _ => return None,
    };
    sample.valid().then_some(Some(sample))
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

fn decode_list<T: Default>(
    value: &Value,
    decode: impl Fn(&Value) -> Option<T>,
) -> Option<Box<[T]>> {
    let Value::List(entries) = value else {
        return None;
    };
    if !matches!(entries.len(), WINDOW | SLOTS) {
        return None;
    }
    let mut slots = entries.iter().map(decode).collect::<Option<Vec<_>>>()?;
    slots.resize_with(SLOTS, T::default);
    Some(slots.into_boxed_slice())
}

impl ProcessingPattern {
    /// The v3.2.1 renderer computes one scroll range from BOTH the number
    /// occupied on either side and the highest occupied index, three per row.
    pub(super) fn last_row(&self) -> usize {
        let rows = |slots: &[Option<Sample>]| {
            let count = slots.iter().flatten().count();
            let last = slots.iter().rposition(Option::is_some).unwrap_or_default();
            (count.saturating_sub(1) / 3).max((last / 3).saturating_sub(2))
        };
        rows(&self.inputs).max(rows(&self.outputs))
    }

    // Preserve the existing compact representation of first-window-only saves.
    // Otherwise retain all original positions, including holes, on both sides.
    fn saved_width(&self) -> usize {
        if self.inputs[WINDOW..]
            .iter()
            .chain(&self.outputs[WINDOW..])
            .any(Option::is_some)
        {
            SLOTS
        } else {
            WINDOW
        }
    }

    pub fn valid(&self) -> bool {
        self.outputs.iter().any(Option::is_some)
            && self
                .inputs
                .iter()
                .zip(&self.alternatives)
                .all(|(input, ids)| input.is_some() || ids.is_empty())
            && self
                .inputs
                .iter()
                .chain(&self.outputs)
                .flatten()
                .all(Sample::valid)
    }

    /// Version, Processing, `ingredients` (input and allowedAlternativeIds,
    /// the ids left out when there are none) and position-preserving `outputs`.
    pub fn item_data(&self) -> Option<Vec<u8>> {
        if !self.valid() {
            return None;
        }
        let width = self.saved_width();
        let ingredients = self.inputs[..width]
            .iter()
            .zip(&self.alternatives)
            .map(|(input, ids)| {
                let Some(input) = input else {
                    return Some(Value::Compound(Compound::new()));
                };
                let mut fields = Compound::from([("input".into(), encode_sample(Some(input))?)]);
                if !ids.is_empty() {
                    fields.insert("allowedAlternativeIds".into(), encode_ids(ids));
                }
                Some(Value::Compound(fields))
            })
            .collect::<Option<Vec<_>>>()?;
        let outputs = self.outputs[..width]
            .iter()
            .map(|output| encode_sample(output.as_ref()))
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
        let mut fields: Compound = fastnbt::from_bytes(data).ok()?;
        // The mapping identifies the paid card, not a fifth recipe field.
        // Keep legacy and current recipe payload validation equally strict.
        if let Some(mapping) = fields.remove("mapping") {
            let Value::Compound(mapping) = mapping else {
                return None;
            };
            if mapping.len() != 2
                || !matches!(mapping.get("type"), Some(Value::String(kind)) if kind == "processing")
                || !matches!(mapping.get("id"), Some(Value::IntArray(id)) if id.len() == 4)
            {
                return None;
            }
        }
        Self::from_item_fields(&fields)
    }

    pub(crate) fn from_item_fields(fields: &Compound) -> Option<Self> {
        if fields.get("Processing") != Some(&Value::Byte(1)) {
            return None;
        }
        let pattern = match fields.get("Version") {
            Some(Value::Int(1)) => Self::from_named_slots(fields)?,
            Some(Value::Int(VERSION)) => {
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
                    Some((Some(decode_sample(ingredient.get("input")?)??), ids))
                })?;
                for (index, (input, ids)) in ingredients.into_iter().enumerate() {
                    pattern.inputs[index] = input;
                    pattern.alternatives[index] = ids;
                }
                pattern.outputs = decode_list(fields.get("outputs")?, decode_sample)?;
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
                    .is_some_and(|index| index < WINDOW)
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
        for index in 0..WINDOW {
            pattern.inputs[index] = match fields.get(&format!("Input_{index}")) {
                Some(value) => Some(Sample::Item(decode_item(value)?)),
                None => None,
            };
            pattern.outputs[index] = match fields.get(&format!("Output_{index}")) {
                Some(value) => Some(Sample::Item(decode_item(value)?)),
                None => None,
            };
        }
        Some(pattern)
    }

    /// `ProcessingIngredient.calculateInputsIncludingAlternatives`: the input,
    /// then every member of its tags that the ingredient allows, without repeats.
    pub fn ingredient_inputs(&self, index: usize, tags: Option<Tags>) -> Vec<Stack> {
        let Some(input) = self
            .inputs
            .get(index)
            .and_then(Option::as_ref)
            .and_then(Sample::item)
        else {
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

    /// Retain the exact sample first; admit the other plain source only from a
    /// currently allowed, exactly two-member vanilla source-fluid tag.
    pub(crate) fn fluid_ingredient_inputs(
        &self,
        index: usize,
        tags: Option<Tags>,
    ) -> Vec<fluid_storage::Resource> {
        let Some(Sample::Fluid { resource, .. }) =
            self.inputs.get(index).and_then(Option::as_ref)
        else {
            return Vec::new();
        };
        let mut inputs = vec![resource.clone()];
        let allowed = &self.alternatives[index];
        if let Some(tags) = tags.filter(|_| !allowed.is_empty())
            && let Some(alternate) = ordinary_fluid_alternate(resource)
            && ordinary_fluid_tags(tags, resource)
                .iter()
                .any(|tag| allowed.binary_search(tag).is_ok())
        {
            inputs.push(alternate);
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

    pub fn same_pattern(&self, other: &Self) -> bool {
        self.alternatives == other.alternatives
            && self.inputs == other.inputs
            && self.outputs == other.outputs
    }
}

#[derive(Clone, Debug, Default)]
pub struct Editor {
    pub enabled: bool,
    pub sample_fluid: bool,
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
            Some(item) if self.sample_fluid => {
                let Some(fluid) = fluid_sample(item) else {
                    return false;
                };
                Some(fluid)
            }
            Some(item) => match item
                .with_count(item.count)
                .and_then(|raw| Stack::parse(&raw))
            {
                Some(item) => Some(Sample::Item(item)),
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
        let width = self.pattern.saved_width();
        let slots = |slots: &[Option<Sample>]| {
            slots[..width]
                .iter()
                .map(|slot| encode_sample(slot.as_ref()))
                .collect::<Option<Vec<_>>>()
                .map(Value::List)
        };
        let mut saved = Compound::from([
            ("version".into(), Value::Int(2)),
            ("enabled".into(), Value::Byte(i8::from(self.enabled))),
            (
                "sampleFluid".into(),
                Value::Byte(i8::from(self.sample_fluid)),
            ),
            ("inputs".into(), slots(&self.pattern.inputs)?),
            ("outputs".into(), slots(&self.pattern.outputs)?),
            (
                "alternatives".into(),
                Value::List(
                    self.pattern.alternatives[..width]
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
            decode_sample(value).filter(|slot| slot.as_ref().is_none_or(Sample::valid))
        };
        let sample_fluid = match saved.get("sampleFluid") {
            None | Some(Value::Byte(0)) => false,
            Some(Value::Byte(1)) => true,
            _ => return None,
        };
        let mut editor = Self {
            enabled,
            sample_fluid,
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

fn fluid_sample(item: &Stack) -> Option<Sample> {
    let resource = if let Some(resource) = fluid_storage::from_bucket(item) {
        resource
    } else {
        // The release drains a copy to identify the first extractable variant.
        // Neither the original stack nor the draft quantity pays its tank.
        let one = item.with_count(1)?;
        let (fluid, _, _) =
            moddedmc_api::services::item_fluid::for_item(&item.id)?.first_drain(&one, u32::MAX)?;
        fluid_storage::Resource {
            id: fluid.id,
            components: if fluid.components.is_empty() {
                Compound::new()
            } else {
                fastnbt::from_bytes(&fluid.components).ok()?
            },
        }
    };
    let sample = Sample::Fluid {
        resource,
        // FluidResourceFactory uses Fabric's bucket amount rather than the
        // sample's remaining volume. The amount screen sets the real recipe.
        droplets: fluid_storage::BUCKET * DROPLETS_PER_MB,
    };
    sample.valid().then_some(sample)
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
    update_shown_editor(world, site, &snapshot, mutate)
}

/// A row click edits the snapshot that its live view just validated, not a
/// subsequently replaced block or another player's newer pattern.
pub fn update_shown_editor<T>(
    world: World<'_>,
    site: Pos,
    snapshot: &moddedmc_api::content::EntitySnapshot,
    mutate: impl FnOnce(&mut Editor) -> Option<T>,
) -> Option<T> {
    let mut root: Compound = fastnbt::from_bytes(&snapshot.nbt).ok()?;
    let mut editor = Editor::decode(&root)?;
    let result = mutate(&mut editor)?;
    editor.encode(&mut root)?;
    let bytes = fastnbt::to_bytes(&root).ok()?;
    world
        .compare_entity(site, snapshot, &bytes)
        .then_some(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ordinary_fluid_tag_only_accepts_the_exact_two_plain_source_members() {
        let water = fluid_storage::Resource::vanilla("minecraft:water");
        let lava = fluid_storage::Resource::vanilla("minecraft:lava");
        assert_eq!(ordinary_fluid_alternate(&water), Some(lava.clone()));
        assert_eq!(ordinary_fluid_alternate(&lava), Some(water.clone()));
        let mut marked = water.clone();
        marked.components.insert("Color".into(), Value::String("blue".into()));
        assert!(ordinary_fluid_alternate(&marked).is_none());
        assert!(ordinary_fluid_alternate(&fluid_storage::Resource::vanilla(
            "minecraft:flowing_water"
        )).is_none());
        assert!(ordinary_fluid_alternate(&fluid_storage::Resource::vanilla(
            "railways:paint"
        )).is_none());
        assert!(ordinary_fluid_tag_members(&[
            lava.id.clone(),
            water.id.clone()
        ]));
        assert!(!ordinary_fluid_tag_members(&[water.id.clone()]));
        assert!(!ordinary_fluid_tag_members(&[
            lava.id,
            "minecraft:flowing_water".into(),
            water.id.clone(),
        ]));
        let mut pattern = ProcessingPattern::default();
        pattern.inputs[0] = Some(Sample::Fluid {
            resource: water.clone(),
            droplets: 81_000,
        });
        pattern.alternatives[0].push("moddedmc_test:ordinary_processing_fluids".into());
        assert_eq!(pattern.fluid_ingredient_inputs(0, None), vec![water]);
    }

    #[test]
    fn expanded_matrices_keep_position_tags_and_released_scroll_limits() -> Result<(), &'static str>
    {
        let mut editor = Editor {
            enabled: true,
            ..Editor::default()
        };
        let sample = Sample::Item(Stack::of("minecraft:birch_log").ok_or("sample")?);
        editor.pattern.inputs[..4].fill(Some(sample.clone()));
        assert_eq!(editor.pattern.last_row(), 1);
        editor.pattern.inputs.fill(None);
        editor.pattern.inputs[80] = Some(sample.clone());
        editor.pattern.alternatives[80] = vec!["minecraft:birch_logs".into()];
        editor.pattern.outputs[56] = Some(sample);
        assert_eq!(editor.pattern.last_row(), 24);
        editor.select_next();
        assert_eq!(editor.selected, Some(80));
        let mut root = Compound::new();
        editor.encode(&mut root).ok_or("save grid")?;
        let restored = Editor::decode(&root).ok_or("restore grid")?;
        assert_eq!(restored.selected, Some(80));
        let bytes = restored
            .pattern
            .item_data()
            .ok_or("encode carried pattern")?;
        let carried = ProcessingPattern::from_item_data(&bytes).ok_or("read pattern")?;
        assert_eq!(carried.inputs, editor.pattern.inputs);
        assert_eq!(carried.outputs, editor.pattern.outputs);
        assert_eq!(carried.alternatives[80], ["minecraft:birch_logs"]);
        editor
            .pattern
            .inputs
            .fill(editor.pattern.outputs[56].clone());
        assert_eq!(editor.pattern.last_row(), 26);
        Ok(())
    }

    // Match the pinned Fabric ResourceAmount and FluidResource map, including
    // a component-sensitive potion output and its exact 81,000-droplet volume.
    #[test]
    fn released_processing_resources_roundtrip_without_turning_fluids_into_items() {
        let fluid = |id: &str, components: Compound| {
            let resource = Compound::from([
                ("type".into(), Value::String("refinedstorage:fluid".into())),
                ("fluid".into(), Value::String(id.into())),
                ("components".into(), Value::Compound(components)),
            ]);
            Compound::from([
                ("resource".into(), Value::Compound(resource)),
                ("amount".into(), Value::Long(81_000)),
            ])
        };
        let input = Value::Compound(Compound::from([(
            "input".into(),
            Value::Compound(fluid("minecraft:water", Compound::new())),
        )]));
        let output = Value::Compound(fluid(
            "create:potion",
            Compound::from([(
                "minecraft:potion_contents".into(),
                Value::Compound(Compound::from([(
                    "potion".into(),
                    Value::String("minecraft:awkward".into()),
                )])),
            )]),
        ));
        let fill = |first| {
            Value::List(
                std::iter::once(first)
                    .chain((1..WINDOW).map(|_| Value::Compound(Compound::new())))
                    .collect(),
            )
        };
        let original = Compound::from([
            ("Version".into(), Value::Int(VERSION)),
            ("Processing".into(), Value::Byte(1)),
            ("ingredients".into(), fill(input)),
            ("outputs".into(), fill(output)),
        ]);
        let encoded = fastnbt::to_bytes(&original).unwrap();
        let pattern = ProcessingPattern::from_item_data(&encoded).expect("released fluid pattern");
        let roundtrip: Compound = fastnbt::from_bytes(&pattern.item_data().unwrap()).unwrap();
        assert_eq!(roundtrip, original);

        let expected = pattern.outputs.clone();
        let card = crate::autocrafting::Installed::Processing(pattern);
        let mapped = card.fresh_item_data().expect("mapping on a paid card");
        let restored = ProcessingPattern::from_item_data(&mapped).expect("mapped fluid recipe");
        assert_eq!(restored.outputs, expected);
        let mut unknown: Compound = fastnbt::from_bytes(&mapped).unwrap();
        unknown.insert("unknown".into(), Value::Byte(1));
        assert!(ProcessingPattern::from_item_data(&fastnbt::to_bytes(&unknown).unwrap()).is_none());
    }
}
