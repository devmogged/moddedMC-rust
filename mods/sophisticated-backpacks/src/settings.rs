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

    #[cfg(test)]
    fn sort_count(
        &self,
        slots: &[Stack],
        native: &impl filters::Native,
        max: impl Fn(&[u8]) -> Option<u32>,
    ) -> Option<Vec<Stack>> {
        self.sort(slots, native, max, |_| None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Native;
    impl filters::Native for Native {
        fn components(&self, a: &[u8], b: &[u8], _: bool, _: bool) -> Option<bool> {
            Some(super::super::same_stack(
                &filters::ghost(a),
                &filters::ghost(b),
            ))
        }
        fn tag(&self, _: &[u8], _: &str) -> Option<bool> {
            Some(false)
        }
        fn hover_name(&self, raw: &[u8]) -> Option<String> {
            match item_id(raw)?.as_str() {
                "minecraft:stone" => Some("A custom name".into()),
                "minecraft:diamond" => Some("Z custom name".into()),
                _ => None,
            }
        }
    }
    #[test]
    fn name_sort_uses_native_names_before_registry_paths() {
        let slots = ["minecraft:diamond", "minecraft:stone"].map(super::super::marker);
        for sort_mode in [SortMode::Name, SortMode::Mod] {
            let settings = Settings {
                sort_mode,
                ..Settings::default()
            };
            let sorted = settings
                .sort(&slots, &Native, |_| Some(64), |_| None)
                .unwrap();
            assert_eq!(
                item_id(sorted[0].as_deref().unwrap()).as_deref(),
                Some("minecraft:stone")
            );
        }
    }
    #[test]
    fn display_selection_rotation_and_depth_survive_reload() {
        let mut settings: Settings = serde_json::from_str("{}").unwrap();
        assert_eq!(settings.display, Display::default());
        settings.display.toggle(46);
        settings.display.toggle(2);
        settings.display.rotate(false);
        for _ in 0..20 {
            settings.display.offset(1);
        }
        let mut restored: Settings =
            serde_json::from_slice(&serde_json::to_vec(&settings).unwrap()).unwrap();
        assert_eq!(restored.display.slot, Some(46));
        assert_eq!(restored.display.rotation, 315);
        assert_eq!(restored.display.depth, 16);
        restored.display.toggle(46);
        assert_eq!(restored.display, Display::default());
    }

    #[test]
    fn tag_sort_uses_membership_count_then_native_identifier_order() {
        let settings = Settings {
            sort_mode: SortMode::Tags,
            ..Settings::default()
        };
        let settings: Settings =
            serde_json::from_slice(&serde_json::to_vec(&settings).unwrap()).unwrap();
        let slots =
            ["minecraft:stone", "minecraft:diamond", "minecraft:stick"].map(super::super::marker);
        let sorted = settings
            .sort(
                &slots,
                &Native,
                |_| Some(64),
                |id| {
                    Some(match id {
                        "minecraft:stone" => vec!["a:z".into()],
                        "minecraft:diamond" => vec!["z:a".into()],
                        _ => vec!["a:a".into(), "a:b".into()],
                    })
                },
            )
            .unwrap();
        assert_eq!(
            sorted
                .iter()
                .map(|s| item_id(s.as_deref().unwrap()).unwrap())
                .collect::<Vec<_>>(),
            ["minecraft:stick", "minecraft:diamond", "minecraft:stone"]
        );
        assert!(
            settings
                .sort(&slots, &Native, |_| Some(64), |_| None)
                .is_none()
        );
    }

    #[test]
    fn memory_and_no_sort_survive_reload_and_sort_preserves_counts() {
        let diamond = super::super::marker("minecraft:diamond").unwrap();
        let stone = super::super::marker("minecraft:stone").unwrap();
        let mut settings = Settings::default();
        assert!(settings.select(3, Some(&diamond)));
        settings.toggle_no_sort(1);
        let settings: Settings =
            serde_json::from_slice(&serde_json::to_vec(&settings).unwrap()).unwrap();
        assert!(!settings.accepts(3, &stone, &Native));
        let before = vec![
            Some(diamond.clone()),
            Some(stone.clone()),
            Some(diamond),
            None,
        ];
        let after = settings.sort_count(&before, &Native, |_| Some(64)).unwrap();
        assert_eq!(after[1], Some(stone));
        assert_eq!(stack_count(after[3].as_deref().unwrap()), Some(2));
        assert!(after[0].is_none() && after[2].is_none());
    }

    #[test]
    fn count_sort_redistributes_stacks_above_current_capacity() {
        let stone = super::super::marker("minecraft:stone").unwrap();
        let mut fields = stack_fields(&stone).unwrap();
        fields.insert("count".into(), Value::Int(65));
        let oversized = fastnbt::to_bytes(&fields).unwrap();
        let settings = Settings::default();
        let before = vec![Some(oversized.clone()), None];
        let after = settings.sort_count(&before, &Native, |_| Some(64)).unwrap();
        assert_eq!(stack_count(after[0].as_deref().unwrap()), Some(64));
        assert_eq!(stack_count(after[1].as_deref().unwrap()), Some(1));
        assert_eq!(item_id(after[0].as_deref().unwrap()), item_id(&stone));
        assert_eq!(item_id(after[1].as_deref().unwrap()), item_id(&stone));
        assert!(
            settings
                .sort_count(&[Some(oversized)], &Native, |_| Some(64))
                .is_none()
        );
    }

    #[test]
    fn count_sort_uses_the_upgraded_capacity_of_a_single_item_template() {
        let stone = super::super::marker("minecraft:stone").unwrap();
        let mut fields = stack_fields(&stone).unwrap();
        fields.insert("count".into(), Value::Int(100));
        let large = fastnbt::to_bytes(&fields).unwrap();
        let before = vec![Some(large.clone()), Some(large)];
        let settings = Settings::default();
        let after = settings
            .sort_count(&before, &Native, |raw| {
                assert_eq!(stack_count(raw), Some(1));
                Some(super::super::stack_effects::limit(
                    "minecraft:stone",
                    64,
                    128,
                ))
            })
            .unwrap();
        assert_eq!(stack_count(after[0].as_deref().unwrap()), Some(128));
        assert_eq!(stack_count(after[1].as_deref().unwrap()), Some(72));
    }

    #[test]
    fn count_sort_combines_equivalent_effective_components_only() {
        struct Effective;
        fn capacity(raw: &[u8]) -> Option<u32> {
            match stack_fields(raw)?.get("components") {
                None => Some(64),
                Some(Value::Compound(fields)) => match fields.get("minecraft:max_stack_size") {
                    Some(Value::Int(n)) => u32::try_from(*n).ok(),
                    _ => None,
                },
                _ => None,
            }
        }
        impl filters::Native for Effective {
            fn components(
                &self,
                a: &[u8],
                b: &[u8],
                components: bool,
                damage: bool,
            ) -> Option<bool> {
                assert!(components && damage);
                Some(capacity(a)? == capacity(b)?)
            }
            fn tag(&self, _: &[u8], _: &str) -> Option<bool> {
                Some(false)
            }
        }
        let stone = super::super::marker("minecraft:stone").unwrap();
        let diamond = super::super::marker("minecraft:diamond").unwrap();
        let with_capacity = |n| {
            let mut fields = stack_fields(&stone).unwrap();
            fields.insert(
                "components".into(),
                Value::Compound([("minecraft:max_stack_size".into(), Value::Int(n))].into()),
            );
            fastnbt::to_bytes(&fields).unwrap()
        };
        let explicit_default = with_capacity(64);
        let different = with_capacity(16);
        let before = vec![
            Some(stone),
            Some(explicit_default),
            Some(different.clone()),
            Some(diamond.clone()),
        ];
        let after = Settings::default()
            .sort_count(&before, &Effective, capacity)
            .unwrap();
        assert_eq!(
            item_id(after[0].as_deref().unwrap()).as_deref(),
            Some("minecraft:stone")
        );
        assert_eq!(stack_count(after[0].as_deref().unwrap()), Some(2));
        assert_eq!(capacity(after[0].as_deref().unwrap()), Some(64));
        assert!(super::super::same_stack(&after[1], &Some(diamond)));
        assert!(super::super::same_stack(&after[2], &Some(different)));
        assert!(after[3].is_none());
    }
}
