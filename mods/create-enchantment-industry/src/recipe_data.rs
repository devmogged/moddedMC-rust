//! Shared readers for Fabric processing recipes in the effective datapack.
use moddedmc_api::resources::Resources;
use serde_json::Value as Json;
use std::collections::BTreeMap;

pub(crate) const UNITS_PER_MB: u64 = 81;

pub(crate) fn paths(resources: Resources) -> Vec<String> {
    let mut paths = BTreeMap::new();
    // The singular native directory wins over the legacy Fabric directory.
    for directory in ["recipes", "recipe"] {
        let prefix = format!("{directory}/");
        for path in resources.list(directory).unwrap_or_default() {
            let Some((namespace, rest)) = path.split_once(':') else {
                continue;
            };
            let Some(rest) = rest.strip_prefix(&prefix) else {
                continue;
            };
            paths.insert(format!("{namespace}:{rest}"), path);
        }
    }
    paths.into_values().collect()
}

#[derive(Debug)]
pub(crate) enum Ingredient {
    Item(String),
    Tag(String),
    Alternatives(Vec<Ingredient>),
}

pub(crate) fn canonical(id: &str) -> String {
    if id.contains(':') {
        id.into()
    } else {
        format!("minecraft:{id}")
    }
}

impl Ingredient {
    pub(crate) fn parse(value: &Json) -> Option<Self> {
        if let Some(items) = value.as_array() {
            return (!items.is_empty()).then_some(Self::Alternatives(
                items.iter().map(Self::parse).collect::<Option<Vec<_>>>()?,
            ));
        }
        let object = value.as_object()?;
        if object.len() != 1 {
            return None;
        }
        if let Some(id) = object.get("item").and_then(Json::as_str) {
            return Some(Self::Item(canonical(id)));
        }
        Some(Self::Tag(canonical(object.get("tag")?.as_str()?)))
    }

    pub(crate) fn matches(
        &self,
        registry: &str,
        id: &str,
        tags: &impl Fn(&str, &str, &str) -> bool,
    ) -> bool {
        match self {
            Self::Item(item) => item == id,
            Self::Tag(tag) => tags(registry, tag, id),
            Self::Alternatives(items) => items.iter().any(|item| item.matches(registry, id, tags)),
        }
    }
}
