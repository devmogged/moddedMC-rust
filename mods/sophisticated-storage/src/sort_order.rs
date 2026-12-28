use std::cmp::Reverse;

use fastnbt::Value;
use moddedmc_api::{stacks::StackInfo, tags, text_localization};

use crate::{API, inventory::Compound};

const SAVED_ORDER: &str = "sortBy";

#[derive(Clone, Copy)]
pub(crate) enum SortBy {
    Name,
    Mod,
    Count,
    Tags,
}

#[derive(Eq, Ord, PartialEq, PartialOrd)]
pub(crate) enum SortKey {
    Name(Vec<u16>),
    Mod(String, Vec<u16>),
    Count(Reverse<u64>, String),
    Tags(Reverse<usize>, Vec<(String, String)>, String),
}

impl SortKey {
    // Java String ordering compares UTF-16 code units, not UTF-8 bytes.
    // Keep the existing name-resolution and lowercasing policy.
    fn by_name(name: &str) -> Self {
        Self::Name(name.to_lowercase().encode_utf16().collect())
    }

    fn by_mod(namespace: &str, name: &str) -> Self {
        Self::Mod(namespace.into(), name.encode_utf16().collect())
    }
}

impl SortBy {
    pub(crate) fn load(data: &Compound) -> Self {
        match data.get(SAVED_ORDER) {
            Some(Value::String(order)) if order == "mod" => Self::Mod,
            Some(Value::String(order)) if order == "count" => Self::Count,
            Some(Value::String(order)) if order == "tags" => Self::Tags,
            _ => Self::Name,
        }
    }

    pub(crate) fn preserves_settings(data: &Compound) -> bool {
        !matches!(Self::load(data), Self::Name)
    }

    pub(crate) fn advance(self, data: &mut Compound) {
        let order = match self {
            Self::Name => "mod",
            Self::Mod => "count",
            Self::Count => "tags",
            Self::Tags => "name",
        };
        data.insert(SAVED_ORDER.into(), Value::String(order.into()));
    }

    pub(crate) fn control(self) -> (&'static str, &'static str) {
        match self {
            Self::Name => ("minecraft:name_tag", "Sort by Name"),
            Self::Mod => ("minecraft:book", "Sort by Mod"),
            Self::Count => ("minecraft:clock", "Sort by Count"),
            Self::Tags => ("minecraft:paper", "Sort by Tags"),
        }
    }

    pub(crate) fn key(
        self,
        id: &str,
        bytes: &[u8],
        info: StackInfo,
        total: u64,
    ) -> Option<SortKey> {
        let (namespace, _) = id.split_once(':')?;
        Some(match self {
            Self::Name => SortKey::by_name(&name(id, bytes, info.block)?),
            Self::Mod => SortKey::by_mod(namespace, &name(id, bytes, info.block)?),
            Self::Count => SortKey::Count(Reverse(total), id.into()),
            Self::Tags => {
                let mut memberships = tags::require()
                    .ok()?
                    .memberships("item", id)?
                    .into_iter()
                    .filter_map(|tag| {
                        let (namespace, path) = tag.split_once(':')?;
                        Some((path.to_owned(), namespace.to_owned()))
                    })
                    .collect::<Vec<_>>();
                // Java resource locations order paths before namespaces.
                memberships.sort_unstable();
                SortKey::Tags(Reverse(memberships.len()), memberships, id.into())
            }
        })
    }
}

fn name(id: &str, bytes: &[u8], block: bool) -> Option<String> {
    let localization = text_localization::require().ok()?;
    let stacks = API.get()?.stacks;
    for component in ["minecraft:custom_name", "minecraft:item_name"] {
        let Some(data) = stacks.component(bytes, component) else {
            continue;
        };
        let data: Compound = fastnbt::from_bytes(&data).ok()?;
        let json = serde_json::to_string(data.get("value")?).ok()?;
        if let Some(text) = localization.resolve(&json) {
            return Some(text);
        }
    }
    let kind = if block { "block" } else { "item" };
    let key = format!("{kind}.{}", id.replace([':', '/'], "."));
    localization.resolve(&serde_json::json!({"translate": key}).to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::inventory::Inventory;

    #[test]
    fn storage_name_and_mod_sort_use_utf16_keys_without_changing_reserved_stock() {
        let rows = [
            ("minecraft:stick", "ZZZ", 3),
            ("minecraft:diamond", "a\u{e000}", 2),
            ("minecraft:gold_ingot", "0", 2),
            ("minecraft:iron_ingot", "a\u{10000}", 3),
            ("minecraft:coal", "a", 1),
            ("minecraft:stone", "Z", 4),
            ("minecraft:granite", "z", 1),
            ("sophisticatedstorage:upgrade_base", "0", 2),
            ("minecraft:copper_ingot", "same", 2),
            ("minecraft:lapis_lazuli", "same", 3),
            ("minecraft:emerald", "0", 4),
        ];
        let stacks = rows
            .iter()
            .enumerate()
            .map(|(index, &(id, name, count))| {
                Value::Compound(Compound::from([
                    ("Slot".into(), Value::Byte(i8::try_from(index).unwrap())),
                    ("id".into(), Value::String(id.into())),
                    ("count".into(), Value::Int(count)),
                    (
                        "components".into(),
                        fastnbt::nbt!({"minecraft:custom_name": name}),
                    ),
                ]))
            })
            .collect();
        let data = Compound::from([
            ("Items".into(), Value::List(stacks)),
            (
                "sophisticatedstorage:noSortSlots".into(),
                Value::IntArray(fastnbt::IntArray::new(vec![0])),
            ),
            (
                "sophisticatedstorage:memorySlots".into(),
                fastnbt::nbt!({"2":"minecraft:gold_ingot"}),
            ),
            ("locked".into(), Value::Byte(1)),
            (
                "lockedSlots".into(),
                fastnbt::nbt!({"10":"minecraft:emerald"}),
            ),
        ]);
        let bytes = fastnbt::to_bytes(&data).unwrap();
        let original = Inventory::read(&bytes, rows.len() + 1).unwrap();
        let snapshot = |inventory: &Inventory| {
            inventory
                .page_stacks(0..inventory.capacity())
                .unwrap()
                .into_iter()
                .map(|stack| stack.map(|raw| fastnbt::from_bytes::<Compound>(&raw).unwrap()))
                .collect::<Vec<_>>()
        };
        let before = snapshot(&original);
        // Non-sort, memory and lock slots remain occupied by their exact
        // original stack. Other slots are stably packed, with their counts
        // and components intact. The last slot stays empty.
        for (mode, expected) in [
            (SortBy::Name, [0, 7, 2, 4, 3, 1, 8, 9, 5, 6, 10, 11]),
            (SortBy::Mod, [0, 5, 2, 4, 3, 1, 8, 9, 6, 7, 10, 11]),
            (SortBy::Count, [0, 5, 2, 3, 9, 8, 1, 7, 4, 6, 10, 11]),
            (SortBy::Tags, [0, 4, 2, 8, 1, 6, 3, 9, 5, 7, 10, 11]),
        ] {
            let mut inventory = original.clone();
            inventory
                .sort(|id, raw, total| {
                    let item: Compound = fastnbt::from_bytes(raw).ok()?;
                    let Value::Compound(components) = item.get("components")? else {
                        return None;
                    };
                    let Value::String(name) = components.get("minecraft:custom_name")? else {
                        return None;
                    };
                    let (namespace, _) = id.split_once(':')?;
                    let key = match mode {
                        SortBy::Name => SortKey::by_name(name),
                        SortBy::Mod => SortKey::by_mod(namespace, name),
                        SortBy::Count => SortKey::Count(Reverse(total), id.into()),
                        SortBy::Tags => SortKey::Tags(Reverse(0), Vec::new(), id.into()),
                    };
                    Some((key, 64))
                })
                .unwrap();
            let expected: Vec<_> = expected
                .into_iter()
                .map(|index| before[index].clone())
                .collect();
            assert_eq!(snapshot(&inventory), expected);
            assert_eq!(inventory.entity_data(), original.entity_data());
        }
    }
}
