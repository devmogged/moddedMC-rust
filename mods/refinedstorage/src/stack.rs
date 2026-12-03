//! Lossless vanilla named-root ItemStack NBT for routing and aggregation. Network comparisons
//! include every component; two swords with different damage or enchantments never merge.

use fastnbt::Value;
use std::cmp::Reverse;
use std::collections::HashMap;

type Compound = HashMap<String, Value>;

#[derive(Clone, Debug)]
pub struct Stack {
    pub raw: Vec<u8>,
    pub id: String,
    pub count: u32,
    pub key: Compound,
}

fn integer(value: &Value) -> Option<i64> {
    match value {
        Value::Byte(v) => Some(i64::from(*v)),
        Value::Short(v) => Some(i64::from(*v)),
        Value::Int(v) => Some(i64::from(*v)),
        Value::Long(v) => Some(*v),
        _ => None,
    }
}

impl Stack {
    pub fn parse(raw: &[u8]) -> Option<Self> {
        if raw.is_empty() || raw.len() > 64 * 1024 {
            return None;
        }
        let mut key: Compound = fastnbt::from_bytes(raw).ok()?;
        let id = match key.get("id")? {
            Value::String(id) if id.contains(':') => id.clone(),
            _ => return None,
        };
        let count = u32::try_from(integer(key.get("count")?)?).ok()?;
        if count == 0 || count > 99 * 64 {
            return None;
        }
        key.remove("count");
        // Ghost and menu stacks carry an empty `components` that saved and
        // container stacks omit; both are the same item.
        if matches!(key.get("components"), Some(Value::Compound(parts)) if parts.is_empty()) {
            key.remove("components");
        }
        Some(Self {
            raw: raw.to_vec(),
            id,
            count,
            key,
        })
    }

    /// `GridResource.getSortName`: the hover name. A plain-text custom name is used as is;
    /// otherwise the item path in title case stands in for the client's translated name.
    pub fn sort_name(&self) -> String {
        if let Some(Value::Compound(components)) = self.key.get("components") {
            match components.get("minecraft:custom_name") {
                Some(Value::String(text)) => return text.clone(),
                Some(Value::Compound(text)) => {
                    if let Some(Value::String(text)) = text.get("text") {
                        return text.clone();
                    }
                }
                _ => {}
            }
        }
        let path = self
            .id
            .split_once(':')
            .map_or(self.id.as_str(), |(_, path)| path);
        path.split('_')
            .map(|word| {
                let mut chars = word.chars();
                chars.next().map_or_else(String::new, |first| {
                    first.to_uppercase().chain(chars).collect()
                })
            })
            .collect::<Vec<_>>()
            .join(" ")
    }

    /// One of a plain item with default components, as a tag member resolves to.
    pub fn of(id: &str) -> Option<Self> {
        Self::parse(
            &fastnbt::to_bytes(&Compound::from([
                ("id".to_owned(), Value::String(id.into())),
                ("count".to_owned(), Value::Int(1)),
            ]))
            .ok()?,
        )
    }

    /// Rewrite only the count. Preserve components and every unknown vanilla/modded key.
    pub fn with_count(&self, count: u32) -> Option<Vec<u8>> {
        if count == 0 || count > 99 * 64 {
            return None;
        }
        let mut nbt = self.key.clone();
        nbt.insert("count".into(), Value::Int(i32::try_from(count).ok()?));
        fastnbt::to_bytes(&nbt).ok()
    }

    pub fn same_item(&self, other: &Self) -> bool {
        self.key == other.key
    }
}

#[derive(Clone, Debug)]
pub struct Request {
    pub sample: Stack,
    pub total: u64,
    pub last_modified: u64,
    pub registry_id: Option<u32>,
}

/// `GridViewType`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ViewType {
    #[default]
    All,
    Autocraftable,
    NonAutocraftable,
}

impl ViewType {
    pub fn accepts(self, autocraftable: bool) -> bool {
        match self {
            Self::All => true,
            Self::Autocraftable => autocraftable,
            Self::NonAutocraftable => !autocraftable,
        }
    }
    /// `ViewTypeSideButtonWidget`'s order.
    pub fn toggle(self) -> Self {
        match self {
            Self::All => Self::Autocraftable,
            Self::Autocraftable => Self::NonAutocraftable,
            Self::NonAutocraftable => Self::All,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Autocraftable => "Autocraftable",
            Self::NonAutocraftable => "Non-autocraftable",
        }
    }
    pub fn icon(self) -> &'static str {
        match self {
            Self::All => "minecraft:chest",
            Self::Autocraftable => "minecraft:crafting_table",
            Self::NonAutocraftable => "minecraft:barrel",
        }
    }
}

/// `GridSortingTypes` in `SortingTypeSideButtonWidget`'s order, defaulting to quantity
/// as the config does.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Sort {
    #[default]
    Quantity,
    Name,
    Id,
    LastModified,
}

impl Sort {
    pub fn toggle(self) -> Self {
        match self {
            Self::Quantity => Self::Name,
            Self::Name => Self::Id,
            Self::Id => Self::LastModified,
            Self::LastModified => Self::Quantity,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::Quantity => "Sort by quantity",
            Self::Name => "Sort by name",
            Self::Id => "Sort by ID",
            Self::LastModified => "Sort by last modified",
        }
    }
    pub fn icon(self) -> &'static str {
        match self {
            Self::Quantity => "minecraft:hopper",
            Self::Name => "minecraft:name_tag",
            Self::Id => "minecraft:comparator",
            Self::LastModified => "minecraft:clock",
        }
    }
}

/// `SortingDirection`; the config default is ascending.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Direction {
    #[default]
    Ascending,
    Descending,
}

impl Direction {
    pub fn toggle(self) -> Self {
        match self {
            Self::Ascending => Self::Descending,
            Self::Descending => Self::Ascending,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::Ascending => "Ascending",
            Self::Descending => "Descending",
        }
    }
    pub fn icon(self) -> &'static str {
        match self {
            Self::Ascending => "minecraft:lime_dye",
            Self::Descending => "minecraft:red_dye",
        }
    }
}

/// `ResourceRepositoryImpl.createSort`: the sorting type, then the name, the whole order
/// reversed when descending. The stack bytes only break remaining ties deterministically.
pub fn sort_requests(requests: &mut [Request], sort: Sort, direction: Direction) {
    let key = |request: &Request| {
        (
            match sort {
                Sort::Quantity => request.total,
                Sort::Name => 0,
                Sort::Id => request.registry_id.map_or(0, |id| u64::from(id) + 1),
                Sort::LastModified => request.last_modified,
            },
            request.sample.sort_name(),
            request.sample.raw.clone(),
        )
    };
    match direction {
        Direction::Ascending => requests.sort_by_cached_key(key),
        Direction::Descending => requests.sort_by_cached_key(|request| Reverse(key(request))),
    }
}

/// Item identity groups preserve component distinctions. Sorted output is stable independent of
/// the order in which link cables and chests were discovered.
#[cfg(test)]
pub fn aggregate(stacks: impl IntoIterator<Item = Stack>) -> Vec<Request> {
    aggregate_counts(stacks.into_iter().map(|stack| {
        let count = u64::from(stack.count);
        (stack, count)
    }))
}

pub fn aggregate_counts(stacks: impl IntoIterator<Item = (Stack, u64)>) -> Vec<Request> {
    // Different item IDs can never match, so avoid a global quadratic scan for a catalogue
    // spanning many modded item types. Compare component NBT only inside the matching ID bucket.
    let mut by_id: HashMap<String, Vec<Request>> = HashMap::new();
    for (stack, count) in stacks {
        let bucket = by_id.entry(stack.id.clone()).or_default();
        if let Some(entry) = bucket.iter_mut().find(|e| e.sample.same_item(&stack)) {
            entry.total = entry.total.saturating_add(count);
        } else {
            bucket.push(Request {
                total: count,
                sample: stack,
                last_modified: 0,
                registry_id: None,
            });
        }
    }
    let mut result: Vec<Request> = by_id.into_values().flatten().collect();
    result.sort_by(|left, right| {
        left.sample
            .id
            .cmp(&right.sample.id)
            .then_with(|| left.sample.raw.cmp(&right.sample.raw))
    });
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aggregate_large_record_without_expanding_into_stacks() {
        let sample = Stack::of("minecraft:iron_ingot").unwrap();
        let requests = aggregate_counts([(sample.clone(), 100_000_000), (sample, 12)]);
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0].total, 100_000_012);
    }

    fn encoded(id: &str, count: i32, damage: i32) -> Vec<u8> {
        fastnbt::to_bytes(&Compound::from([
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
        .unwrap()
    }

    #[test]
    fn component_differences_are_distinct_and_count_is_lossless() {
        let first = Stack::parse(&encoded("minecraft:diamond_sword", 1, 7)).unwrap();
        let changed = Stack::parse(&encoded("minecraft:diamond_sword", 1, 8)).unwrap();
        assert!(!first.same_item(&changed));
        let new = Stack::parse(&first.with_count(4).unwrap()).unwrap();
        assert_eq!(new.count, 4);
        assert_eq!(new.key, first.key);
        assert!(Stack::parse(&encoded("minecraft:stone", 0, 0)).is_none());
        assert!(Stack::parse(&encoded("minecraft:stone", -1, 0)).is_none());
    }

    #[test]
    fn aggregation_separates_components_and_uses_exact_totals() {
        let a = Stack::parse(&encoded("minecraft:iron_ingot", 17, 0)).unwrap();
        let b = Stack::parse(&encoded("minecraft:iron_ingot", 30, 0)).unwrap();
        let c = Stack::parse(&encoded("minecraft:iron_ingot", 5, 1)).unwrap();
        let result = aggregate([a, b, c]);
        assert_eq!(result.len(), 2);
        assert_eq!(result.iter().map(|request| request.total).sum::<u64>(), 52);
        assert!(result.iter().any(|request| request.total == 47));
    }

    #[test]
    fn quantity_ties_fall_back_to_the_name_and_descending_reverses_both() {
        let iron = Stack::parse(&encoded("beta:iron_ingot", 3, 0)).unwrap();
        let copper = Stack::parse(&encoded("alpha:copper_ingot", 3, 0)).unwrap();
        let diamond = Stack::parse(&encoded("alpha:diamond", 7, 0)).unwrap();
        let mut requests = aggregate([iron, copper, diamond]);
        let ids = |requests: &[Request]| {
            requests
                .iter()
                .map(|request| request.sample.id.clone())
                .collect::<Vec<_>>()
        };
        sort_requests(&mut requests, Sort::Quantity, Direction::Ascending);
        assert_eq!(
            ids(&requests),
            ["alpha:copper_ingot", "beta:iron_ingot", "alpha:diamond"]
        );
        sort_requests(&mut requests, Sort::Quantity, Direction::Descending);
        assert_eq!(
            ids(&requests),
            ["alpha:diamond", "beta:iron_ingot", "alpha:copper_ingot"]
        );
        // The namespace does not take part in the name.
        sort_requests(&mut requests, Sort::Name, Direction::Ascending);
        assert_eq!(
            ids(&requests),
            ["alpha:copper_ingot", "alpha:diamond", "beta:iron_ingot"]
        );
        assert_eq!(requests[0].sample.sort_name(), "Copper Ingot");
    }

    #[test]
    fn registry_sort_uses_numeric_ids_and_name_ties_in_both_directions() {
        let mut requests = aggregate([
            Stack::of("minecraft:diamond").unwrap(),
            Stack::of("minecraft:emerald").unwrap(),
            Stack::of("minecraft:gold_ingot").unwrap(),
            Stack::of("example:unknown").unwrap(),
        ]);
        for request in &mut requests {
            request.registry_id = match request.sample.id.as_str() {
                "minecraft:diamond" | "minecraft:gold_ingot" => Some(10),
                "minecraft:emerald" => Some(2),
                _ => None,
            };
        }
        sort_requests(&mut requests, Sort::Id, Direction::Ascending);
        assert_eq!(
            requests
                .iter()
                .map(|r| r.sample.id.as_str())
                .collect::<Vec<_>>(),
            [
                "example:unknown",
                "minecraft:emerald",
                "minecraft:diamond",
                "minecraft:gold_ingot"
            ]
        );
        sort_requests(&mut requests, Sort::Id, Direction::Descending);
        assert_eq!(
            requests
                .iter()
                .map(|r| r.sample.id.as_str())
                .collect::<Vec<_>>(),
            [
                "minecraft:gold_ingot",
                "minecraft:diamond",
                "minecraft:emerald",
                "example:unknown"
            ]
        );
    }

    #[test]
    fn last_modified_uses_player_timestamp_then_name_in_both_directions() {
        let mut requests = aggregate([
            Stack::of("minecraft:diamond").unwrap(),
            Stack::of("minecraft:emerald").unwrap(),
            Stack::of("minecraft:gold_ingot").unwrap(),
        ]);
        for request in &mut requests {
            request.last_modified = match request.sample.id.as_str() {
                "minecraft:diamond" => 20,
                "minecraft:emerald" => 10,
                _ => 0,
            };
        }
        sort_requests(&mut requests, Sort::LastModified, Direction::Ascending);
        assert_eq!(requests[0].sample.id, "minecraft:gold_ingot");
        assert_eq!(requests[1].sample.id, "minecraft:emerald");
        assert_eq!(requests[2].sample.id, "minecraft:diamond");
        sort_requests(&mut requests, Sort::LastModified, Direction::Descending);
        assert_eq!(requests[0].sample.id, "minecraft:diamond");
    }
}
