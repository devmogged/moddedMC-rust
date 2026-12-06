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
    Name(String),
    Mod(String, String),
    Count(Reverse<u64>, String),
    Tags(Reverse<usize>, Vec<(String, String)>, String),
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
            Self::Name => SortKey::Name(name(id, bytes, info.block)?.to_lowercase()),
            Self::Mod => SortKey::Mod(namespace.into(), name(id, bytes, info.block)?),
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
