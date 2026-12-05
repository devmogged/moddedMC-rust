//! Stock Ticker's ordered physical filter categories and per-player folding.
use crate::{
    belt_inventory::count,
    filtering::{Compound, compound, matches_sample},
    logistics_network::Frequency,
    processing_recipes::item_id,
};
use fastnbt::{IntArray, Value};
use std::collections::BTreeSet;

pub(crate) const UNSORTED: i32 = -1;
pub(crate) const MAX_CATEGORIES: usize = 64;

pub(crate) fn valid_filter(item: &Value) -> bool {
    count(item) == 1
        && matches!(
            item_id(item),
            Some(
                crate::list_filter::ID
                    | crate::attribute_filter::ID
                    | crate::logistics_package::FILTER
            )
        )
}

pub(crate) fn filters(fields: &Compound) -> Option<Vec<Value>> {
    match fields.get("Categories") {
        None => Some(Vec::new()),
        Some(Value::List(items))
            if items.len() <= MAX_CATEGORIES && items.iter().all(valid_filter) =>
        {
            Some(items.clone())
        }
        _ => None,
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Categories {
    pub(crate) filters: Vec<Value>,
    pub(crate) hidden: BTreeSet<i32>,
}

impl Categories {
    pub(crate) fn load(fields: &Compound, owner: Frequency) -> Option<Self> {
        let filters = filters(fields)?;
        let hidden = match fields.get("HiddenCategories") {
            None => BTreeSet::new(),
            Some(Value::List(players)) => players
                .iter()
                .find_map(|value| {
                    let entry = compound(value)?;
                    if !matches!(entry.get("Id"), Some(Value::IntArray(id)) if id[..] == owner) {
                        return None;
                    }
                    let Value::IntArray(indices) = entry.get("Indices")? else {
                        return None;
                    };
                    Some(indices.iter().copied().collect())
                })
                .unwrap_or_default(),
            _ => return None,
        };
        Some(Self { filters, hidden })
    }

    pub(crate) fn contains(&self, index: i32) -> bool {
        index == UNSORTED || usize::try_from(index).is_ok_and(|i| i < self.filters.len())
    }

    pub(crate) fn category(&self, item: &Value) -> i32 {
        self.filters
            .iter()
            .position(|filter| matches_sample(filter, item, false, 16))
            .map_or(UNSORTED, |i| i as i32)
    }

    pub(crate) fn name(&self, index: i32) -> String {
        if index == UNSORTED {
            return "Unsorted".into();
        }
        let Some(filter) = self.filters.get(index as usize) else {
            return "Unknown category".into();
        };
        let name = compound(filter)
            .and_then(|fields| fields.get("components"))
            .and_then(compound)
            .and_then(|parts| parts.get("minecraft:custom_name"))
            .and_then(|name| match name {
                Value::String(s) => Some(
                    serde_json::from_str::<serde_json::Value>(s)
                        .ok()
                        .and_then(|value| {
                            value
                                .as_str()
                                .or_else(|| value.get("text")?.as_str())
                                .map(str::to_owned)
                        })
                        .unwrap_or_else(|| s.clone()),
                ),
                Value::Compound(fields) => match fields.get("text") {
                    Some(Value::String(s)) => Some(s.clone()),
                    _ => None,
                },
                _ => None,
            })
            .filter(|name| !name.trim().is_empty())
            .unwrap_or_else(|| match item_id(filter) {
                Some(crate::list_filter::ID) => "List Filter".into(),
                Some(crate::attribute_filter::ID) => "Attribute Filter".into(),
                Some(crate::logistics_package::FILTER) => "Package Filter".into(),
                _ => format!("Category {}", index + 1),
            });
        name.chars().filter(|c| !c.is_control()).take(28).collect()
    }

    pub(crate) fn rename(&mut self, index: i32, name: &str) -> Option<()> {
        if index < 0 || name.encode_utf16().count() > 28 || name.chars().any(char::is_control) {
            return None;
        }
        let Value::Compound(item) = self.filters.get_mut(index as usize)? else {
            return None;
        };
        let Value::Compound(parts) = item
            .entry("components".into())
            .or_insert_with(|| Value::Compound(Compound::new()))
        else {
            return None;
        };
        if name.trim().is_empty() {
            parts.remove("minecraft:custom_name");
        } else {
            parts.insert("minecraft:custom_name".into(), Value::String(name.into()));
        }
        Some(())
    }

    pub(crate) fn visible(&self, items: &[(Value, i32)], selected: Option<i32>) -> Vec<usize> {
        let mut indices: Vec<_> = items
            .iter()
            .enumerate()
            .filter_map(|(i, (item, _))| {
                let category = self.category(item);
                (selected.is_none_or(|group| group == category) && !self.hidden.contains(&category))
                    .then_some((category, i))
            })
            .collect();
        // The first matching filter owns each item. The unclassified group is last.
        indices.sort_by_key(|&(category, i)| {
            (
                if category == UNSORTED {
                    i32::MAX
                } else {
                    category
                },
                i,
            )
        });
        indices.into_iter().map(|(_, i)| i).collect()
    }

    pub(crate) fn write_filters(&self, fields: &mut Compound) {
        fields.insert("Categories".into(), Value::List(self.filters.clone()));
    }

    pub(crate) fn write_hidden(&self, fields: &mut Compound, owner: Frequency) -> Option<()> {
        let Value::List(players) = fields
            .entry("HiddenCategories".into())
            .or_insert_with(|| Value::List(Vec::new()))
        else {
            return None;
        };
        players.retain(|value| {
            !compound(value).is_some_and(
                |entry| matches!(entry.get("Id"), Some(Value::IntArray(id)) if id[..] == owner),
            )
        });
        if !self.hidden.is_empty() {
            players.push(Value::Compound(Compound::from([
                ("Id".into(), Value::IntArray(IntArray::new(owner.to_vec()))),
                (
                    "Indices".into(),
                    Value::IntArray(IntArray::new(self.hidden.iter().copied().collect())),
                ),
            ])));
        }
        Some(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn filter(items: &[&str], name: &str) -> Value {
        let samples = items
            .iter()
            .map(|id| fastnbt::nbt!({"id":*id,"count":1i32}))
            .collect::<Vec<_>>();
        fastnbt::nbt!({"id":"create:filter","count":1i32,"components":{
            "minecraft:custom_name":name,
            "minecraft:custom_data":{"create:list_filter":{"Items":samples}}
        }})
    }

    #[test]
    fn ordered_first_match_and_private_hidden_groups() {
        let items = [
            "minecraft:stone",
            "minecraft:diamond",
            "minecraft:gold_ingot",
        ]
        .map(|id| (fastnbt::nbt!({"id":id,"count":1i32}), 8));
        let mut categories = Categories {
            filters: vec![
                filter(&["minecraft:diamond"], "Gems"),
                filter(&["minecraft:diamond", "minecraft:gold_ingot"], "Metals"),
            ],
            hidden: BTreeSet::new(),
        };
        assert_eq!(categories.visible(&items, None), vec![1, 2, 0]);
        assert_eq!(categories.visible(&items, Some(1)), vec![2]);
        assert_eq!(categories.name(0), "Gems");
        let original = categories.clone();
        categories.rename(0, "Precious stones").unwrap();
        assert_eq!(categories.name(0), "Precious stones");
        assert_eq!(categories.visible(&items, None), vec![1, 2, 0]);
        assert!(categories.rename(0, "x".repeat(29).as_str()).is_none());
        categories.rename(0, "").unwrap();
        assert_eq!(categories.name(0), "List Filter");
        categories = original;
        categories.hidden.insert(0);
        assert_eq!(categories.visible(&items, None), vec![2, 0]);
        let mut fields = Compound::new();
        categories.write_filters(&mut fields);
        categories.write_hidden(&mut fields, [1, 2, 3, 4]).unwrap();
        assert_eq!(
            Categories::load(&fields, [1, 2, 3, 4]),
            Some(categories.clone())
        );
        assert!(
            Categories::load(&fields, [4, 3, 2, 1])
                .unwrap()
                .hidden
                .is_empty()
        );
        categories.hidden.clear();
        categories.write_hidden(&mut fields, [1, 2, 3, 4]).unwrap();
        assert_eq!(Categories::load(&fields, [1, 2, 3, 4]), Some(categories));
    }
}
