//! Bag-local memory and no-sort settings. Missing fields migrate old records.
use super::{Stack, Value, filters, item_id, stack_count, stack_fields};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum SortMode {
    Name,
    #[default]
    Count,
    Mod,
    Tags,
}

impl SortMode {
    pub fn next(self) -> Self {
        match self {
            Self::Name => Self::Mod,
            Self::Mod => Self::Count,
            Self::Count => Self::Tags,
            Self::Tags => Self::Name,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Name => "Name",
            Self::Count => "Count",
            Self::Mod => "Mod",
            Self::Tags => "Tags",
        }
    }
}

/// Backpacks display at most one inventory slot. Selection is independent
/// of the stack currently occupying that slot.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Display {
    pub slot: Option<usize>,
    pub rotation: u16,
    pub depth: i8,
    pub color: u8,
}

impl Default for Display {
    fn default() -> Self {
        Self {
            slot: None,
            rotation: 0,
            depth: 0,
            color: 14,
        }
    }
}

impl Display {
    pub fn toggle(&mut self, slot: usize) {
        if self.slot == Some(slot) {
            self.slot = None;
            self.rotation = 0;
            self.depth = 0;
        } else if self.slot.is_none() {
            self.slot = Some(slot);
            self.rotation = 0;
            self.depth = 0;
        }
    }

    pub fn rotate(&mut self, clockwise: bool) {
        if self.slot.is_some() {
            self.rotation = (self.rotation % 360 + if clockwise { 45 } else { 315 }) % 360;
        }
    }

    pub fn offset(&mut self, delta: i8) {
        if self.slot.is_some() {
            self.depth = self.depth.saturating_add(delta).clamp(-16, 16);
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Settings {
    pub memory: BTreeMap<usize, Vec<u8>>,
    pub no_sort: BTreeSet<usize>,
    pub ignore_components: bool,
    pub sort_mode: SortMode,
    pub display: Display,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            memory: BTreeMap::new(),
            no_sort: BTreeSet::new(),
            ignore_components: true,
            sort_mode: SortMode::default(),
            display: Display::default(),
        }
    }
}

impl Settings {
    pub fn accepts(&self, slot: usize, raw: &[u8], native: &impl filters::Native) -> bool {
        self.memory
            .get(&slot)
            .is_none_or(|template| self.matches(template, raw, native))
    }
    pub fn matches(&self, template: &[u8], raw: &[u8], native: &impl filters::Native) -> bool {
        item_id(template).is_some_and(|id| Some(id) == item_id(raw))
            && (self.ignore_components
                || native.components(template, raw, true, true) == Some(true))
    }
    pub fn select(&mut self, slot: usize, raw: Option<&[u8]>) -> bool {
        if self.memory.remove(&slot).is_some() {
            return true;
        }
        let Some(template) = raw.and_then(filters::ghost) else {
            return false;
        };
        self.memory.insert(slot, template);
        true
    }
    pub fn toggle_no_sort(&mut self, slot: usize) {
        if !self.no_sort.remove(&slot) {
            self.no_sort.insert(slot);
        }
    }
    /// Preserve effective components and plan the complete inventory before
    /// replacing anything.
    /// A native capacity failure or an impossible memory layout rejects the sort.
    pub fn sort(
        &self,
        slots: &[Stack],
        native: &impl filters::Native,
        max: impl Fn(&[u8]) -> Option<u32>,
        tags: impl Fn(&str) -> Option<Vec<String>>,
    ) -> Option<Vec<Stack>> {
        let mut result = vec![None; slots.len()];
        let mut groups: Vec<(Vec<u8>, u32, u32)> = Vec::new();
        for (index, slot) in slots.iter().enumerate() {
            if self.no_sort.contains(&index) {
                result[index] = slot.clone();
                continue;
            }
            let Some(raw) = slot else {
                continue;
            };
            let count = u32::try_from(stack_count(raw)?).ok()?;
            let template = filters::ghost(raw)?;
            let limit = max(&template)?;
            if limit == 0 {
                return None;
            }
            let id = item_id(&template)?;
            if let Some((_, total, old_limit)) = groups.iter_mut().find(|(s, _, _)| {
                super::same_stack(&Some(s.clone()), &Some(template.clone()))
                    || (item_id(s).as_ref() == Some(&id)
                        && native.components(s, &template, true, true) == Some(true))
            }) {
                if *old_limit != limit {
                    return None;
                }
                *total = total.checked_add(count)?;
            } else {
                groups.push((template, count, limit));
            }
        }
        // ResourceLocation's natural ordering compares path before namespace.
        fn location_key(id: &str) -> (&str, &str) {
            let (namespace, path) = id.split_once(':').unwrap_or(("minecraft", id));
            (path, namespace)
        }
        let mut memberships = BTreeMap::new();
        if self.sort_mode == SortMode::Tags {
            for (raw, _, _) in &groups {
                let id = item_id(raw)?;
                if let std::collections::btree_map::Entry::Vacant(entry) = memberships.entry(id) {
                    let mut values = tags(entry.key())?;
                    values.sort_by(|a, b| location_key(a).cmp(&location_key(b)));
                    values.dedup();
                    entry.insert(values);
                }
            }
        }
        fn fallback_name(raw: &[u8], id: &str) -> String {
            if let Some(Value::Compound(components)) =
                stack_fields(raw).and_then(|mut fields| fields.remove("components"))
            {
                for key in ["minecraft:custom_name", "minecraft:item_name"] {
                    match components.get(key) {
                        Some(Value::String(text)) => return text.clone(),
                        Some(Value::Compound(text)) => {
                            if let Some(Value::String(text)) = text.get("text") {
                                return text.clone();
                            }
                        }
                        _ => {}
                    }
                }
            }
            location_key(id).0.replace('_', " ")
        }
        // Resolve each effective stack name once, before comparing groups.
        let names: BTreeMap<_, _> = if matches!(self.sort_mode, SortMode::Name | SortMode::Mod) {
            groups
                .iter()
                .map(|(raw, _, _)| {
                    let id = item_id(raw)?;
                    let name = native
                        .hover_name(raw)
                        .unwrap_or_else(|| fallback_name(raw, &id));
                    Some((raw.clone(), name))
                })
                .collect::<Option<_>>()?
        } else {
            BTreeMap::new()
        };
        groups.sort_by(|a, b| {
            let ai = item_id(&a.0).unwrap_or_default();
            let bi = item_id(&b.0).unwrap_or_default();
            match self.sort_mode {
                SortMode::Count => b.1.cmp(&a.1).then_with(|| ai.cmp(&bi)),
                SortMode::Name => names[&a.0].to_lowercase().cmp(&names[&b.0].to_lowercase()),
                SortMode::Mod => location_key(&ai)
                    .1
                    .cmp(location_key(&bi).1)
                    .then_with(|| names[&a.0].cmp(&names[&b.0])),
                SortMode::Tags => {
                    if ai == bi {
                        return std::cmp::Ordering::Equal;
                    }
                    let at = &memberships[&ai];
                    let bt = &memberships[&bi];
                    bt.len()
                        .cmp(&at.len())
                        .then_with(|| {
                            at.iter()
                                .map(|s| location_key(s))
                                .cmp(bt.iter().map(|s| location_key(s)))
                        })
                        .then_with(|| ai.cmp(&bi))
                }
            }
        });
        fn fill(slot: &mut Stack, group: &mut (Vec<u8>, u32, u32)) -> Option<()> {
            let n = group.1.min(group.2);
            let mut fields = stack_fields(&group.0)?;
            fields.insert("count".into(), Value::Int(i32::try_from(n).ok()?));
            *slot = Some(fastnbt::to_bytes(&fields).ok()?);
            group.1 -= n;
            Some(())
        }
        for (index, slot) in result.iter_mut().enumerate() {
            if self.no_sort.contains(&index) || !self.memory.contains_key(&index) {
                continue;
            }
            if let Some(group) = groups
                .iter_mut()
                .find(|(raw, n, _)| *n > 0 && self.accepts(index, raw, native))
            {
                fill(slot, group)?;
            }
        }
        for (index, slot) in result.iter_mut().enumerate() {
            if self.no_sort.contains(&index) || self.memory.contains_key(&index) {
                continue;
            }
            if let Some(group) = groups.iter_mut().find(|(_, n, _)| *n > 0) {
                fill(slot, group)?;
            }
        }
        groups.iter().all(|(_, n, _)| *n == 0).then_some(result)
    }
}
