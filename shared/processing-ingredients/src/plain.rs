//! Whole-input decoders selected by the released machine adapter.
//! These do not resolve host stack components: typed operands use RecipeInput instead.
use std::{collections::HashSet, sync::Arc};

use serde_json::Value as Json;

enum Leaf<'a> {
    Item(&'a str),
    Tag(&'a str),
}

fn item(raw: &Json) -> Option<&str> {
    raw.get("item")?.as_str()
}
fn tag(raw: &Json) -> Option<&str> {
    raw.get("tag")?.as_str()
}
fn text_leaf(text: &str) -> Leaf<'_> {
    match text.strip_prefix('#') {
        Some(id) => Leaf::Tag(id),
        None => Leaf::Item(text),
    }
}

/// Forge/NeoForge ports with object leaves, recursive unions, and a rejected whole
/// operand when any child is unsupported. Item IDs stay as the resolver supplied them.
pub fn strict_item_tag_union(
    raw: &Json,
    tags: &mut impl FnMut(&str) -> Vec<String>,
) -> Option<Vec<String>> {
    fn append(
        raw: &Json,
        tags: &mut impl FnMut(&str) -> Vec<String>,
        out: &mut Vec<String>,
    ) -> Option<()> {
        if let Some(list) = raw.as_array() {
            for child in list {
                append(child, tags, out)?;
            }
        } else {
            // This strict release adapter accepts an exact ordinary leaf,
            // never an item or tag with discarded predicate fields.
            if raw.as_object()?.len() != 1 {
                return None;
            }
            match item(raw)
                .map(Leaf::Item)
                .or_else(|| tag(raw).map(Leaf::Tag))?
            {
                Leaf::Item(id) => out.push(id.to_owned()),
                Leaf::Tag(id) => out.extend(tags(id)),
            }
        }
        Some(())
    }
    let mut output = Vec::new();
    append(raw, tags, &mut output)?;
    Some(output)
}

/// Create's imported legacy compatibility admits bare IDs and ignores unsupported
/// children; its existing port did not validate IDs until constructing the recipe.
pub fn append_legacy_processing(
    raw: &Json,
    tags: &mut impl FnMut(&str) -> Vec<String>,
    out: &mut HashSet<String>,
) {
    if let Some(list) = raw.as_array() {
        for child in list {
            append_legacy_processing(child, tags, out);
        }
        return;
    }
    match raw
        .as_str()
        .map(text_leaf)
        .or_else(|| item(raw).map(Leaf::Item))
        .or_else(|| tag(raw).map(Leaf::Tag))
    {
        Some(Leaf::Item(id)) => {
            out.insert(legacy_processing_id(id));
        }
        Some(Leaf::Tag(id)) => out.extend(tags(id)),
        None => {}
    }
}

pub fn legacy_processing_id(id: &str) -> String {
    if id.contains(':') {
        id.to_owned()
    } else {
        format!("minecraft:{id}")
    }
}

/// Legacy simple cooking accepts string and object leaves but only a flat union.
/// Plain item IDs use the native identifier domain, and air is not an ingredient.
pub fn legacy_cooking_items(
    raw: &Json,
    tags: &mut impl FnMut(&str) -> Vec<String>,
) -> Option<Vec<String>> {
    let mut output = Vec::new();
    for raw in raw
        .as_array()
        .map_or(std::slice::from_ref(raw), Vec::as_slice)
    {
        let leaf = raw
            .as_str()
            .map(text_leaf)
            .or_else(|| tag(raw).map(Leaf::Tag))
            .or_else(|| item(raw).map(text_leaf))?;
        match leaf {
            Leaf::Item(id) => {
                let id = super::canonical(id)?;
                if id == "minecraft:air" {
                    return None;
                }
                output.push(id);
            }
            Leaf::Tag(id) => output.extend(tags(id)),
        }
    }
    Some(output)
}

/// Compare plain admitted operands when a release distinguishes ordered item lists.
/// Flat disjoint alternatives are provable; overlapping or unsupported selectors
/// cannot supply a multiplicity proxy. This does not change ordinary matching.
pub fn ordered_plain_items(
    raw: &Json,
    tags: &mut impl FnMut(&str) -> Option<Arc<[String]>>,
) -> Option<Vec<String>> {
    let mut values = Vec::new();
    let mut seen = HashSet::new();
    for raw in raw
        .as_array()
        .map_or(std::slice::from_ref(raw), Vec::as_slice)
    {
        let leaf = if let Some(text) = raw.as_str() {
            text_leaf(text)
        } else if raw.as_object().is_some_and(|obj| obj.len() == 1) {
            item(raw)
                .map(Leaf::Item)
                .or_else(|| tag(raw).map(Leaf::Tag))?
        } else {
            return None;
        };
        let members = match leaf {
            Leaf::Item(id) => Arc::from([super::canonical(id)?]),
            Leaf::Tag(id) => tags(&super::canonical(id)?)?,
        };
        for id in members.iter() {
            if id == "minecraft:air"
                || !seen.insert(id.clone())
                || values.len() >= super::MAX_ENTRIES
            {
                return None;
            }
            values.push(id.clone());
        }
    }
    (!values.is_empty()).then_some(values)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn tags(id: &str) -> Vec<String> {
        match id {
            "demo:metals" => vec!["minecraft:copper_ingot".to_owned()],
            _ => Vec::new(),
        }
    }

    #[test]
    fn each_release_selects_its_operand_compatibility_without_cross_widening() {
        let nested = json!([{"item":"stone"}, [{"tag":"demo:metals"}]]);
        assert_eq!(
            strict_item_tag_union(&nested, &mut tags).unwrap(),
            ["stone", "minecraft:copper_ingot"]
        );
        assert!(legacy_cooking_items(&nested, &mut tags).is_none());
        let mixed = json!(["stone", "#demo:metals", {"unknown":"dirt"}, {"item":"stone"}]);
        assert!(strict_item_tag_union(&mixed, &mut tags).is_none());
        assert!(legacy_cooking_items(&mixed, &mut tags).is_none());
        let mut loose = HashSet::new();
        append_legacy_processing(&mixed, &mut tags, &mut loose);
        assert_eq!(
            loose,
            HashSet::from([
                "minecraft:stone".to_owned(),
                "minecraft:copper_ingot".to_owned()
            ])
        );
        let cooked = json!([{"item":"stone"}, {"item":"#demo:metals"}, "#demo:empty"]);
        assert_eq!(
            legacy_cooking_items(&cooked, &mut tags).unwrap(),
            ["minecraft:stone", "minecraft:copper_ingot"]
        );
        for invalid in [json!("air"), json!("bad item"), json!([["stone"]])] {
            assert!(legacy_cooking_items(&invalid, &mut tags).is_none());
        }
    }

    #[test]
    fn strict_object_union_refuses_ambiguous_or_hidden_predicates() {
        let compile = |raw: &Json| {
            crate::RecipeInput::compile(
                raw,
                &mut tags,
                strict_item_tag_union,
                |_, _| panic!("ordinary input must not encode a component stack"),
                crate::unchanged_component,
            )
        };
        let valid = json!([{"item":"minecraft:stone"}, [{"tag":"demo:metals"}]]);
        let input = compile(&valid).unwrap();
        assert_eq!(
            input.ordinary_items().unwrap(),
            ["minecraft:copper_ingot", "minecraft:stone"]
        );

        for invalid in [
            json!({"item":"minecraft:stone","tag":"demo:metals"}),
            json!({"item":null,"tag":"demo:metals"}),
            json!({"item":"minecraft:stone","components":{"minecraft:custom_data":{"Marker":2688}}}),
            json!({"tag":"demo:metals","components":{}}),
            json!({"item":"minecraft:stone","count":1}),
            json!({"item":"minecraft:stone","unknown":true}),
        ] {
            assert!(!crate::needs_predicate(&invalid));
            assert!(compile(&invalid).is_none(), "{invalid}");
            let nested = json!([{"item":"minecraft:stone"}, [{"tag":"demo:metals"}, invalid]]);
            assert!(compile(&nested).is_none(), "{nested}");
        }
    }
}
