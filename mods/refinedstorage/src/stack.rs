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
        moddedmc_block_components::stack_images::omit_empty_patch(&mut key);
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
        fastnbt::to_bytes(&self.fields_with_count(count)?).ok()
    }

    pub(crate) fn fields_with_count(&self, count: u32) -> Option<Compound> {
        if count == 0 || count > 99 * 64 {
            return None;
        }
        let mut fields = self.key.clone();
        fields.insert("count".into(), Value::Int(i32::try_from(count).ok()?));
        Some(fields)
    }

    /// Parsing normalizes an empty component patch and removes the count.
    pub fn plain(&self) -> bool {
        self.key.len() == 1 && self.key.contains_key("id")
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
pub fn sort_requests(
    requests: &mut [Request],
    sort: Sort,
    direction: Direction,
    text: moddedmc_api::text_localization::StackText,
) {
    sort_requests_with_name(requests, sort, direction, |stack| {
        text.resolve(&stack.raw, false)
            .unwrap_or_else(|| stack.sort_name())
    });
}

fn sort_requests_with_name(
    requests: &mut [Request],
    sort: Sort,
    direction: Direction,
    name: impl Fn(&Stack) -> String,
) {
    let key = |request: &Request| {
        (
            match sort {
                Sort::Quantity => request.total,
                Sort::Name => 0,
                Sort::Id => request.registry_id.map_or(0, |id| u64::from(id) + 1),
                Sort::LastModified => request.last_modified,
            },
            // Java String.compareTo compares UTF-16 code units, not UTF-8 bytes.
            name(&request.sample).encode_utf16().collect::<Vec<_>>(),
            request.sample.raw.clone(),
        )
    };
    match direction {
        Direction::Ascending => requests.sort_by_cached_key(key),
        Direction::Descending => requests.sort_by_cached_key(|request| Reverse(key(request))),
    }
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
mod sort_tests {
    use super::*;

    fn named(id: &str, name: &str, priority: u32) -> Request {
        let raw = fastnbt::to_bytes(&fastnbt::nbt!({
            "id": id,
            "count": 1,
            "components": {"minecraft:custom_name": {"text": name}},
        }))
        .unwrap();
        Request {
            sample: Stack::parse(&raw).unwrap(),
            total: u64::from(priority),
            last_modified: u64::from(priority),
            registry_id: Some(priority),
        }
    }

    fn names(requests: &[Request]) -> Vec<String> {
        requests
            .iter()
            .map(|request| request.sample.sort_name())
            .collect()
    }

    #[test]
    fn item_grid_name_sort_uses_java_utf16_order_and_reverses_it() {
        let mut requests = [
            named("minecraft:stone", "A\u{e000}", 1),
            named("minecraft:stone", "a", 1),
            named("minecraft:stone", "A\u{1f642}", 1),
            named("minecraft:stone", "A", 1),
            named("minecraft:stone", "A\u{2003}", 1),
        ];
        sort_requests_with_name(
            &mut requests,
            Sort::Name,
            Direction::Ascending,
            Stack::sort_name,
        );
        assert_eq!(
            names(&requests),
            ["A", "A\u{2003}", "A\u{1f642}", "A\u{e000}", "a"]
        );
        sort_requests_with_name(
            &mut requests,
            Sort::Name,
            Direction::Descending,
            Stack::sort_name,
        );
        assert_eq!(
            names(&requests),
            ["a", "A\u{e000}", "A\u{1f642}", "A\u{2003}", "A"]
        );
    }

    #[test]
    fn numeric_sorts_keep_priority_then_java_name_and_the_native_raw_tie() {
        for sort in [Sort::Quantity, Sort::Id, Sort::LastModified] {
            let mut requests = [
                named("minecraft:stone", "A\u{e000}", 1),
                named("minecraft:sand", "A\u{1f642}", 1),
                named("minecraft:dirt", "0", 2),
                named("minecraft:stone", "A\u{1f642}", 1),
            ];
            sort_requests_with_name(
                &mut requests,
                sort,
                Direction::Ascending,
                Stack::sort_name,
            );
            assert_eq!(
                names(&requests),
                ["A\u{1f642}", "A\u{1f642}", "A\u{e000}", "0"]
            );
            assert!(requests[0].sample.raw < requests[1].sample.raw);
            sort_requests_with_name(
                &mut requests,
                sort,
                Direction::Descending,
                Stack::sort_name,
            );
            assert_eq!(
                names(&requests),
                ["0", "A\u{e000}", "A\u{1f642}", "A\u{1f642}"]
            );
            assert!(requests[2].sample.raw > requests[3].sample.raw);
        }
    }
}
