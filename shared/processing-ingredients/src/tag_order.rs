//! Order-sensitive recipe routing must not use the sorted membership API as source order.
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use moddedmc_api::{
    resources::{ResourceEntry, Resources},
    stacks::ItemStacks,
    tags::Tags,
};
use serde_json::Value as Json;

use crate::{MAX_DEPTH, MAX_ENTRIES, MAX_NODES, canonical};

/// Resolve an item's tag in original pack order, per compiled recipe-book generation.
/// Unknown or inconsistent source order remains unknown, rather than sorted into an
/// apparently equivalent list. Membership for ordinary matching is unchanged.
pub fn pack_item_tag_order(
    resources: Resources,
    tags: Tags,
    stacks: ItemStacks,
) -> impl FnMut(&str) -> Option<Arc<[String]>> {
    let generation = resources.generation();
    let source = move |id: &str| resources.read_stack(id, generation);
    let members = move |tag: &str| tags.values("item", tag);
    let known = move |id: &str| id != "minecraft:air" && stacks.registry_id(id).is_some();
    let mut cache = HashMap::<String, Option<Arc<[String]>>>::new();
    move |tag| {
        let tag = canonical(tag)?;
        cache
            .entry(tag.clone())
            .or_insert_with(|| {
                let mut budget = MAX_NODES;
                PackOrder {
                    source: &source,
                    members: &members,
                    known: &known,
                }
                .read(&tag, 0, &mut budget)
                .map(Arc::from)
            })
            .clone()
    }
}

struct Tag<'a> {
    replace: bool,
    values: &'a [Json],
    remove: &'a [Json],
}

impl<'a> Tag<'a> {
    fn parse(raw: &'a Json) -> Option<Self> {
        let obj = raw.as_object()?;
        if obj
            .keys()
            .any(|key| !matches!(key.as_str(), "replace" | "values" | "remove"))
        {
            return None;
        }
        let entries = |key| match obj.get(key) {
            Some(entries) => entries.as_array().map(Vec::as_slice),
            None => Some(&[][..]),
        };
        Some(Self {
            replace: obj.get("replace").map_or(Some(false), Json::as_bool)?,
            values: entries("values")?,
            remove: entries("remove")?,
        })
    }
}

fn tag_entry(raw: &Json) -> Option<(&str, bool)> {
    if let Some(id) = raw.as_str() {
        return Some((id, true));
    }
    let obj = raw.as_object()?;
    if obj
        .keys()
        .any(|key| !matches!(key.as_str(), "id" | "required"))
    {
        return None;
    }
    Some((
        obj.get("id")?.as_str()?,
        obj.get("required").map_or(Some(true), Json::as_bool)?,
    ))
}

struct PackOrder<'a, S, M, K> {
    source: &'a S,
    members: &'a M,
    known: &'a K,
}

impl<S, M, K> PackOrder<'_, S, M, K>
where
    S: Fn(&str) -> Option<Vec<ResourceEntry>>,
    M: Fn(&str) -> Option<Vec<String>>,
    K: Fn(&str) -> bool,
{
    fn read(&self, id: &str, depth: usize, budget: &mut usize) -> Option<Vec<String>> {
        if depth > MAX_DEPTH {
            return None;
        }
        *budget = budget.checked_sub(1)?;
        let (namespace, path) = id.split_once(':')?;
        let declared = (self.members)(id)?;
        let live: HashSet<_> = declared
            .iter()
            .filter(|item| (self.known)(item))
            .cloned()
            .collect();
        if live.len() <= 1 && declared.len() == live.len() {
            return Some(live.into_iter().collect());
        }
        let files = (self.source)(&format!("{namespace}:tags/item/{path}.json"))?;
        // Both layouts can feed the same native category. The distinct source
        // stacks cannot prove their interleaving, even if their sets coincide.
        if (self.source)(&format!("{namespace}:tags/items/{path}.json")).is_some() {
            return None;
        }
        let parsed = files
            .iter()
            .map(|file| serde_json::from_slice::<Json>(&file.bytes).ok())
            .collect::<Option<Vec<_>>>()?;
        let layers = parsed.iter().map(Tag::parse).collect::<Option<Vec<_>>>()?;
        let replaces = layers.iter().rposition(|layer| layer.replace);
        // The native baseline ships compiled vanilla tag values, not their original
        // files. Only a real replace tells us those order-sensitive rows are absent.
        if namespace == "minecraft" && replaces.is_none() {
            return None;
        }
        let mut values = Vec::new();
        let mut present = HashSet::new();
        for layer in layers.iter().skip(replaces.unwrap_or(0)) {
            if layer.values.len().checked_add(layer.remove.len())? > MAX_ENTRIES {
                return None;
            }
            for entry in layer.values {
                for item in self.expand(entry, depth, budget)? {
                    if present.insert(item.clone()) {
                        values.push(item);
                    }
                    if values.len() > MAX_ENTRIES {
                        return None;
                    }
                }
            }
            for entry in layer.remove {
                let removed: HashSet<_> = self.expand(entry, depth, budget)?.into_iter().collect();
                values.retain(|id| !removed.contains(id));
                present.retain(|id| !removed.contains(id));
            }
        }
        // A raw pack stack is only evidence of order, never authority to fabricate
        // an ingredient member the active native registry does not actually contain.
        (present == live).then_some(values)
    }

    fn expand(&self, entry: &Json, depth: usize, budget: &mut usize) -> Option<Vec<String>> {
        let (id, required) = tag_entry(entry)?;
        if let Some(tag) = id.strip_prefix('#') {
            let tag = canonical(tag)?;
            if !required && (self.members)(&tag).is_none() {
                return Some(Vec::new());
            }
            return self.read(&tag, depth + 1, budget);
        }
        let id = canonical(id)?;
        if (self.known)(&id) {
            Some(vec![id])
        } else if required {
            None
        } else {
            Some(Vec::new())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(name: &str) -> String {
        format!("minecraft:{name}")
    }

    fn fixture(bytes: &str) -> ResourceEntry {
        ResourceEntry {
            pack_id: "case".to_owned(),
            bytes: bytes.as_bytes().to_vec(),
        }
    }

    #[test]
    fn matching_members_need_real_pack_order_and_keep_replace_remove_readd() {
        let known = |_: &str| true;
        let members = |id: &str| {
            (id != "demo:absent").then(|| [item("iron_ingot"), item("gold_ingot")].to_vec())
        };
        let source = |path: &str| {
            Some(match path {
                "demo:tags/item/base.json" => {
                    vec![fixture(r#"{"values":["gold_ingot","iron_ingot"]}"#)]
                }
                "demo:tags/item/alias.json" => vec![fixture(
                    r##"{"values":["#demo:base",{"id":"#demo:absent","required":false},"gold_ingot"]}"##,
                )],
                "demo:tags/item/changed.json" => vec![
                    fixture(r##"{"values":["#demo:base"],"remove":["gold_ingot"]}"##),
                    fixture(r#"{"values":["gold_ingot"]}"#),
                ],
                "minecraft:tags/item/replaced.json" => vec![
                    fixture(r#"{"values":["stone"]}"#),
                    fixture(r#"{"replace":true,"values":["gold_ingot","iron_ingot"]}"#),
                ],
                "demo:tags/items/merged.json" => {
                    vec![fixture(r#"{"values":["iron_ingot","gold_ingot"]}"#)]
                }
                path if path.contains(":tags/items/") => return None,
                _ => vec![fixture(r#"{"values":["gold_ingot","iron_ingot"]}"#)],
            })
        };
        let order = PackOrder {
            source: &source,
            members: &members,
            known: &known,
        };
        let read = |key| order.read(key, 0, &mut 64);
        assert_eq!(
            read("demo:alias").unwrap(),
            [item("gold_ingot"), item("iron_ingot")]
        );
        assert_eq!(
            read("demo:changed").unwrap(),
            [item("iron_ingot"), item("gold_ingot")]
        );
        assert_eq!(
            read("minecraft:replaced").unwrap(),
            [item("gold_ingot"), item("iron_ingot")]
        );
        assert_eq!(read("minecraft:compiled"), None);
        assert_eq!(read("demo:merged"), None);
    }

    #[test]
    fn cyclic_or_inconsistent_order_is_not_a_recipe_proof() {
        let known = |_: &str| true;
        let members = |_: &str| Some([item("iron_ingot"), item("gold_ingot")].to_vec());
        let source = |path: &str| {
            Some(vec![fixture(match path {
                "demo:tags/item/cycle.json" => r##"{"values":["#demo:cycle"]}"##,
                path if path.contains(":tags/items/") => return None,
                _ => r#"{"values":["stone","iron_ingot"]}"#,
            })])
        };
        let order = PackOrder {
            source: &source,
            members: &members,
            known: &known,
        };
        assert_eq!(order.read("demo:cycle", 0, &mut 64), None);
        assert_eq!(order.read("demo:inconsistent", 0, &mut 64), None);
    }

    #[test]
    fn a_missing_required_member_is_not_an_ordered_singleton() {
        let known = |id: &str| id == "minecraft:gold_ingot";
        let members = |_: &str| Some(vec![item("gold_ingot"), "missing:ingot".into()]);
        let source = |path: &str| {
            Some(vec![fixture(match path {
                "demo:tags/item/required.json" => r#"{"values":["gold_ingot","missing:ingot"]}"#,
                "demo:tags/item/optional.json" => {
                    r#"{"values":["gold_ingot",{"id":"missing:ingot","required":false}]}"#
                }
                _ => return None,
            })])
        };
        let order = PackOrder {
            source: &source,
            members: &members,
            known: &known,
        };
        assert_eq!(order.read("demo:required", 0, &mut 64), None);
        assert_eq!(
            order.read("demo:optional", 0, &mut 64).unwrap(),
            [item("gold_ingot")]
        );
    }
}
