//! Loader conditions at machine recipe-book reload. Package presence and tag contents
//! are independent facts: a registered output is not proof that a loader mod is present.
use std::collections::BTreeSet;

use moddedmc_api::{resources, tags};
use serde::{Deserialize, Deserializer};
use serde_json::Value;

mod release_aliases;
pub mod sophisticated;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Loader {
    Forge,
    Neo,
    Fabric,
}
impl Loader {
    fn ns(self) -> &'static str {
        match self {
            Self::Forge => "forge",
            Self::Neo => "neoforge",
            Self::Fabric => "fabric",
        }
    }
}

/// Preserve the distinction between an absent field and an explicitly invalid null.
fn supplied<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Value>, D::Error> {
    Value::deserialize(d).map(Some)
}
#[derive(Default, Deserialize)]
pub struct Fields {
    #[serde(default, rename = "conditions", deserialize_with = "supplied")]
    forge: Option<Value>,
    #[serde(default, rename = "forge:conditions", deserialize_with = "supplied")]
    qualified_forge: Option<Value>,
    #[serde(default, rename = "neoforge:conditions", deserialize_with = "supplied")]
    neo: Option<Value>,
    #[serde(
        default,
        rename = "fabric:load_conditions",
        deserialize_with = "supplied"
    )]
    fabric: Option<Value>,
}

#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Node<'a> {
    Mod(&'a str),
    Tag(&'static str, &'a str),
    Not(Box<Node<'a>>),
    And(BTreeSet<Node<'a>>),
    Or(BTreeSet<Node<'a>>),
}

impl<'a> Node<'a> {
    fn group(and: bool, children: impl Iterator<Item = Option<Self>>) -> Option<Self> {
        let mut out = BTreeSet::new();
        for child in children {
            match child? {
                Self::And(v) if and => out.extend(v),
                Self::Or(v) if !and => out.extend(v),
                v => {
                    out.insert(v);
                }
            }
        }
        match out.len() {
            0 => None,
            1 => out.pop_first(),
            _ if and => Some(Self::And(out)),
            _ => Some(Self::Or(out)),
        }
    }
    fn not(self) -> Self {
        if let Self::Not(v) = self {
            *v
        } else {
            Self::Not(Box::new(self))
        }
    }
    fn evaluate(
        &self,
        pack: &impl Fn(&str) -> Option<bool>,
        tag: &impl Fn(&str, &str) -> Option<bool>,
    ) -> Option<bool> {
        match self {
            Self::Mod("minecraft") => Some(true),
            Self::Mod(id) => pack(release_aliases::native_package(id)),
            Self::Tag(registry, id) => tag(registry, id),
            Self::Not(v) => Some(!v.evaluate(pack, tag)?),
            Self::And(all) => {
                for x in all {
                    if !x.evaluate(pack, tag)? {
                        return Some(false);
                    }
                }
                Some(true)
            }
            Self::Or(any) => {
                for x in any {
                    if x.evaluate(pack, tag)? {
                        return Some(true);
                    }
                }
                Some(false)
            }
        }
    }
}
fn package_id(id: &str) -> bool {
    (1..=64).contains(&id.len())
        && !matches!(
            id,
            "java" | "forge" | "neoforge" | "fabricloader" | "fabric-api"
        )
        && id.as_bytes()[0].is_ascii_lowercase()
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"_-".contains(&b))
}
fn tag_id(id: &str) -> bool {
    let (ns, path) = id.split_once(':').unwrap_or(("minecraft", id));
    !ns.is_empty()
        && !path.is_empty()
        && ns
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"_.-".contains(&b))
        && path
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"_.-/".contains(&b))
}
fn children(raw: &Value) -> Option<&[Value]> {
    let vals = raw.as_array()?;
    (1..=128).contains(&vals.len()).then_some(vals)
}
fn parse<'a>(raw: &'a Value, loader: Loader, budget: &mut usize, depth: usize) -> Option<Node<'a>> {
    *budget = budget.checked_sub(1)?;
    if depth > 16 {
        return None;
    }
    let fields = raw.as_object()?;
    if fields.len() != 2 {
        return None;
    }
    let key = if loader == Loader::Fabric {
        "condition"
    } else {
        "type"
    };
    let (ns, op) = fields.get(key)?.as_str()?.split_once(':')?;
    if loader == Loader::Neo && ns == "createaddition" && op == "has_fluid_tag" {
        let id = fields.get("fluidTag")?.as_str()?;
        return tag_id(id).then_some(Node::Tag("fluid", id));
    }
    if ns != loader.ns() {
        return None;
    }
    match op {
        "mod_loaded" if loader != Loader::Fabric => {
            let id = fields.get("modid")?.as_str()?;
            package_id(id).then_some(Node::Mod(id))
        }
        "all_mods_loaded" if loader == Loader::Fabric => Node::group(
            true,
            children(fields.get("values")?)?.iter().map(|v| {
                let id = v.as_str()?;
                package_id(id).then_some(Node::Mod(id))
            }),
        ),
        "not" => Some(parse(fields.get("value")?, loader, budget, depth + 1)?.not()),
        "and" | "or" if loader != Loader::Fabric => Node::group(
            op == "and",
            children(fields.get("values")?)?
                .iter()
                .map(|v| parse(v, loader, budget, depth + 1)),
        ),
        "tag_empty" if loader == Loader::Neo => {
            let id = fields.get("tag")?.as_str()?;
            tag_id(id).then_some(Node::Tag("item", id).not())
        }
        _ => None,
    }
}

fn decide(
    fields: [(Loader, Option<&Value>); 4],
    pack: &impl Fn(&str) -> Option<bool>,
    tag: &impl Fn(&str, &str) -> Option<bool>,
) -> Option<bool> {
    let mut budget = 512;
    let mut normalized = None;
    let mut count = 0;
    let mut fabric = false;
    for (loader, list) in fields {
        let Some(list) = list else { continue };
        count += 1;
        fabric |= loader == Loader::Fabric;
        let node = Node::group(
            true,
            children(list)?
                .iter()
                .map(|v| parse(v, loader, &mut budget, 0)),
        )?;
        if normalized.as_ref().is_some_and(|n| n != &node) {
            return None;
        }
        normalized = Some(node);
    }
    if count > 2 || (count == 2 && !fabric) {
        return None;
    }
    normalized.map_or(Some(true), |node| node.evaluate(pack, tag))
}
/// Resolve a verified Java loader id against actual native manifests, not item namespaces.
pub fn packaged_present(resources: resources::Resources, id: &str) -> Option<bool> {
    if id == "minecraft" {
        Some(true)
    } else {
        resources.packaged_mod_present(release_aliases::native_package(id))
    }
}
fn pack(id: &str) -> Option<bool> {
    resources::require().ok()?.packaged_mod_present(id)
}
fn tag(registry: &str, id: &str) -> Option<bool> {
    let tags = tags::require().ok()?;
    let qualified;
    let id = if id.contains(':') {
        id
    } else {
        qualified = format!("minecraft:{id}");
        &qualified
    };
    // A missing tag is an empty collection in the loader's context.
    Some(tags.values(registry, id).is_some_and(|v| !v.is_empty()))
}
impl Fields {
    pub fn enabled(&self) -> bool {
        decide(
            [
                (Loader::Forge, self.forge.as_ref()),
                (Loader::Forge, self.qualified_forge.as_ref()),
                (Loader::Neo, self.neo.as_ref()),
                (Loader::Fabric, self.fabric.as_ref()),
            ],
            &pack,
            &tag,
        ) == Some(true)
    }
}
pub fn enabled(raw: &Value) -> bool {
    if !raw.is_object() {
        return false;
    }
    decide(
        [
            (Loader::Forge, raw.get("conditions")),
            (Loader::Forge, raw.get("forge:conditions")),
            (Loader::Neo, raw.get("neoforge:conditions")),
            (Loader::Fabric, raw.get("fabric:load_conditions")),
        ],
        &pack,
        &tag,
    ) == Some(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn decision(raw: &Value) -> Option<bool> {
        decide(
            [
                (Loader::Forge, raw.get("conditions")),
                (Loader::Forge, raw.get("forge:conditions")),
                (Loader::Neo, raw.get("neoforge:conditions")),
                (Loader::Fabric, raw.get("fabric:load_conditions")),
            ],
            &|p| Some(p == "sophisticated-backpacks"),
            &|r, t| Some(r == "fluid" && t == "c:biodiesel"),
        )
    }
    #[test]
    fn same_java_presence_and_fabric_conjunction_match_even_with_duplicates() {
        let p = json!({"type":"forge:mod_loaded","modid":"sophisticatedbackpacks"});
        assert_eq!(
            decision(
                &json!({"conditions":[p],"fabric:load_conditions":[{"condition":"fabric:all_mods_loaded","values":["sophisticatedbackpacks","sophisticatedbackpacks"]}]})
            ),
            Some(true)
        );
        assert_eq!(
            decision(
                &json!({"conditions":[p],"fabric:load_conditions":[{"condition":"fabric:all_mods_loaded","values":["other"]}]})
            ),
            None
        );
    }
    #[test]
    fn unknowns_and_explicit_nulls_are_not_an_unconditional_recipe() {
        let invalid = json!({"neoforge:conditions":[{"type":"neoforge:or","values":[{"type":"neoforge:mod_loaded","modid":"minecraft"},{"type":"unknown:flag","value":false}]}]});
        assert_eq!(decision(&invalid), None);
        assert!(
            !serde_json::from_value::<Fields>(json!({"neoforge:conditions":null}))
                .unwrap()
                .enabled()
        );
        assert_eq!(decision(&json!({})), Some(true));
        assert!(!enabled(&json!(null)));
        assert_eq!(
            decision(
                &json!({"neoforge:conditions":[{"type":"neoforge:not","value":{"type":"neoforge:mod_loaded","modid":"java"}}]})
            ),
            None
        );
    }
    #[test]
    fn empty_item_tags_and_nonempty_fluid_tags_remain_independent() {
        assert_eq!(
            decision(
                &json!({"neoforge:conditions":[{"type":"neoforge:not","value":{"type":"neoforge:tag_empty","tag":"c:dusts/diamond"}}]})
            ),
            Some(false)
        );
        assert_eq!(
            decision(
                &json!({"neoforge:conditions":[{"type":"createaddition:has_fluid_tag","fluidTag":"c:biodiesel"}]})
            ),
            Some(true)
        );
        assert_eq!(
            decision(
                &json!({"neoforge:conditions":[{"type":"createaddition:has_fluid_tag","fluidTag":"bad::tag"}]})
            ),
            None
        );
    }
}
