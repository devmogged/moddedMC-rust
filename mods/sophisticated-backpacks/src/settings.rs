//! Bag-local memory and no-sort settings. Missing fields migrate old records.
use super::{Stack, Value, filters, item_id, stack_count, stack_fields};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum SortMode {
    #[default]
    Name,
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
    pub no_sort_color: sophisticated_template_data::NoSortColor,
    pub ignore_components: bool,
    pub another_player_can_open: bool,
    pub search: sophisticated_template_data::SearchSettings,
    pub sort_mode: SortMode,
    pub display: Display,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            memory: BTreeMap::new(),
            no_sort: BTreeSet::new(),
            no_sort_color: Default::default(),
            ignore_components: true,
            another_player_can_open: true,
            search: sophisticated_template_data::SearchSettings::default(),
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
    /// Bulk controls apply to the whole backpack, not the displayed page.
    /// Empty ordinary slots can be excluded from sorting but are not memories.
    pub fn select_all(&mut self, memory: bool, select: bool, items: &[Stack]) -> bool {
        if memory {
            let mut next = if select {
                self.memory.clone()
            } else {
                BTreeMap::new()
            };
            if select {
                next.extend(
                    items
                        .iter()
                        .enumerate()
                        .filter_map(|(i, stack)| Some((i, filters::ghost(stack.as_deref()?)?))),
                );
            }
            if next.len() == self.memory.len()
                && next.iter().all(|(slot, template)| {
                    self.memory.get(slot).is_some_and(|prior| {
                        stack_fields(prior).is_some_and(|fields| {
                            stack_fields(template).is_some_and(|other| fields == other)
                        })
                    })
                })
            {
                return false;
            }
            self.memory = next;
        } else {
            let next = if select {
                (0..items.len()).collect()
            } else {
                BTreeSet::new()
            };
            if next == self.no_sort {
                return false;
            }
            self.no_sort = next;
        }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_sort_preference_is_name_but_explicit_modes_roundtrip() -> Result<(), serde_json::Error> {
        assert_eq!(Settings::default().sort_mode, SortMode::Name);
        assert_eq!(
            serde_json::from_str::<Settings>("{}")?.sort_mode,
            SortMode::Name
        );
        for (literal, mode) in [
            ("name", SortMode::Name),
            ("mod", SortMode::Mod),
            ("count", SortMode::Count),
            ("tags", SortMode::Tags),
        ] {
            let json = serde_json::json!({"sort_mode": literal, "another_player_can_open": false});
            let settings: Settings = serde_json::from_value(json)?;
            assert_eq!(settings.sort_mode, mode);
            assert!(!settings.another_player_can_open);
            let saved = serde_json::to_value(&settings)?;
            assert_eq!(saved["sort_mode"], literal);
            assert_eq!(serde_json::from_value::<Settings>(saved)?, settings);
        }
        Ok(())
    }

    #[test]
    fn worn_sharing_setting_preserves_an_explicit_opt_out() {
        let old: Settings = serde_json::from_str("{}").unwrap();
        assert_eq!(
            serde_json::to_value(&old).unwrap()["another_player_can_open"],
            true
        );
        let restricted: Settings =
            serde_json::from_str(r#"{"another_player_can_open":false,"ignore_components":false}"#)
                .unwrap();
        let saved = serde_json::to_value(&restricted).unwrap();
        assert_eq!(saved["another_player_can_open"], false);
        assert_eq!(saved["ignore_components"], false);
    }

    #[test]
    fn bulk_settings_preserve_empty_memories_sort_exclusions_and_live_cargo() {
        let gold = super::super::marker("minecraft:gold_ingot").unwrap();
        let iron = super::super::marker("minecraft:iron_ingot").unwrap();
        let mut items = vec![None; 92];
        items[0] = Some(gold.clone());
        items[91] = Some(iron.clone());
        let mut settings = Settings::default();
        assert!(settings.select(45, Some(&gold)));
        assert!(settings.select_all(true, true, &items));
        assert_eq!(
            settings.memory.keys().copied().collect::<Vec<_>>(),
            [0, 45, 91]
        );
        assert!(!settings.select_all(true, true, &items));
        assert!(settings.select_all(false, true, &items));
        assert_eq!(settings.no_sort.len(), 92);
        assert!(settings.select_all(true, false, &items));
        assert_eq!(settings.no_sort.len(), 92);
        assert!(settings.select_all(false, false, &items));
        assert_eq!(items[0], Some(gold));
        assert_eq!(items[91], Some(iron));
    }
}
