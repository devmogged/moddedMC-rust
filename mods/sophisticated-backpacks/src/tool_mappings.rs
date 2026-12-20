//! Data-driven manual tool selection. The registry is refreshed with datapacks.
use super::{Host, item_id};
use serde_json::Value;
use std::collections::HashSet;
use std::sync::{LazyLock, Mutex};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Block,
    Entity,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Target {
    Exact(String),
    Namespace(String),
    Predicate(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Tool {
    Exact(String),
    Tag(String),
    NoComponents(String),
}

#[derive(Default)]
struct Registry {
    rules: Vec<(Kind, Target, Vec<Tool>)>,
    mapped_namespaces: HashSet<String>,
}

fn namespace(id: &str) -> &str {
    id.split_once(':').map_or("minecraft", |(ns, _)| ns)
}

fn qualify(id: &str) -> String {
    if id.contains(':') {
        id.to_owned()
    } else {
        format!("minecraft:{id}")
    }
}

fn target(value: &Value, kind: Kind) -> Option<Target> {
    if let Some(id) = value.as_str() {
        return if id.contains(':') {
            Some(Target::Exact(id.to_owned()))
        } else if kind == Kind::Block {
            Some(Target::Namespace(id.to_owned()))
        } else {
            None
        };
    }
    let predicate = value.get("type")?.as_str()?;
    match (kind, predicate) {
        (Kind::Block, "all" | "rail" | "item_handler")
        | (Kind::Entity, "animal" | "living" | "bee" | "tameable") => {
            Some(Target::Predicate(predicate.to_owned()))
        }
        _ => None,
    }
}

fn tool(value: &Value) -> Option<Tool> {
    if let Some(id) = value.as_str() {
        return Some(Tool::Exact(qualify(id)));
    }
    match value.get("type")?.as_str()? {
        "tag" => Some(Tool::Tag(qualify(value.get("tag")?.as_str()?))),
        "nocomponents" => Some(Tool::NoComponents(qualify(value.get("item")?.as_str()?))),
        _ => None,
    }
}

impl Registry {
    fn add(&mut self, kind: Kind, target: Target, tools: Vec<Tool>) {
        if tools.is_empty() {
            return;
        }
        // Direct object rules and released mod-wide rules both mark their
        // namespace as mapped. Context predicates do not claim a namespace.
        let mapped_namespace = match &target {
            Target::Exact(id) => Some(namespace(id)),
            Target::Namespace(id) => Some(id.as_str()),
            Target::Predicate(_) => None,
        };
        if let Some(namespace) = mapped_namespace {
            self.mapped_namespaces.insert(namespace.to_owned());
        }
        self.rules.push((kind, target, tools));
    }

    fn read(&mut self, value: &Value, kind: Kind) {
        let (key, objects) = match kind {
            Kind::Block => ("block_tools", "blocks"),
            Kind::Entity => ("entity_tools", "entities"),
        };
        if value.get("disabled").and_then(Value::as_bool) == Some(true) {
            return;
        }
        let Some(entries) = value.get(key).and_then(Value::as_array) else {
            return;
        };
        for entry in entries.iter().filter_map(Value::as_object) {
            if entry.len() == 1 {
                let Some((name, tools)) = entry.iter().next() else {
                    continue;
                };
                let Some(tools) = tools.as_array() else {
                    continue;
                };
                let target = if name.contains(':') {
                    Target::Exact(name.clone())
                } else {
                    Target::Namespace(name.clone())
                };
                self.add(kind, target, tools.iter().filter_map(tool).collect());
            } else if entry.len() == 2
                && let (Some(targets), Some(tools)) = (
                    entry.get(objects).and_then(Value::as_array),
                    entry.get("tools").and_then(Value::as_array),
                )
            {
                let tools: Vec<_> = tools.iter().filter_map(tool).collect();
                for target in targets.iter().filter_map(|value| target(value, kind)) {
                    self.add(kind, target, tools.clone());
                }
            }
        }
    }

    fn matches(
        &self,
        target_object: (Kind, &str),
        item: &str,
        max_count: u32,
        predicate: impl Fn(&str) -> bool,
        tag: impl Fn(&str) -> bool,
        no_components: bool,
    ) -> bool {
        let (kind, object) = target_object;
        self.rules.iter().any(|(rule_kind, target, tools)| {
            *rule_kind == kind
                && match target {
                    Target::Exact(id) => id == object,
                    Target::Namespace(id) => id == namespace(object),
                    Target::Predicate(name) => predicate(name),
                }
                && tools.iter().any(|tool| match tool {
                    Tool::Exact(id) => id == item,
                    Tool::Tag(id) => tag(id),
                    Tool::NoComponents(id) => id == item && no_components,
                })
        }) || (namespace(object) != "minecraft"
            && namespace(object) == namespace(item)
            && max_count == 1
            && !self.mapped_namespaces.contains(namespace(object)))
    }
}

fn default_entity_rules(registry: &mut Registry) {
    registry.read(
        &serde_json::json!({"entity_tools": [
            {"minecraft:cow": ["minecraft:bucket"]},
            {"entities": [{"type": "animal"}], "tools": ["minecraft:lead"]}
        ]}),
        Kind::Entity,
    );
}

static MAPPINGS: LazyLock<Mutex<(u64, Registry)>> = LazyLock::new(|| {
    let mut registry = Registry::default();
    default_entity_rules(&mut registry);
    Mutex::new((0, registry))
});

fn refresh(registry: &mut (u64, Registry)) {
    let Ok(resources) = moddedmc_api::resources::require() else {
        return;
    };
    let generation = resources.generation();
    if generation == 0 || registry.0 == generation {
        return;
    }
    let Some(ids) = resources.list("registry") else {
        return;
    };
    let mut next = Registry::default();
    let mut release_entities = false;
    for id in ids {
        if !id.ends_with(".json") {
            continue;
        }
        let Some(value) = resources
            .read(&id)
            .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
        else {
            continue;
        };
        if let Some(required) = value.get("mod").and_then(Value::as_str)
            && resources.packaged_mod_present(required) != Some(true)
        {
            continue;
        }
        if id == "sophisticatedbackpacks:registry/entity_tools.json" {
            release_entities = true;
        }
        // Compatibility with both the filename loader and explicit type.
        let kind = value
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or_else(|| {
                id.rsplit('/')
                    .next()
                    .unwrap_or(&id)
                    .trim_end_matches(".json")
            });
        match kind {
            "block_tools" => next.read(&value, Kind::Block),
            "entity_tools" => next.read(&value, Kind::Entity),
            _ => {}
        }
    }
    if !release_entities {
        default_entity_rules(&mut next);
    }
    *registry = (generation, next);
}

pub(super) fn matches(
    host: &Host,
    kind: Kind,
    object: &str,
    raw: &[u8],
    predicate: impl Fn(&str) -> bool,
) -> bool {
    let Some(item) = item_id(raw) else {
        return false;
    };
    let Some(info) = host.stacks.info(raw) else {
        return false;
    };
    let Ok(mut registry) = MAPPINGS.lock() else {
        return false;
    };
    refresh(&mut registry);
    registry.1.matches(
        (kind, object),
        &item,
        info.max_count,
        predicate,
        |tag| host.tags.contains("item", tag, &item),
        host.stacks.components_empty(raw) == Some(true),
    )
}

#[cfg(test)]
mod namespace_fallback_tests {
    use super::*;

    fn block_matches(registry: &Registry, object: &str, item: &str, max_count: u32) -> bool {
        registry.matches(
            (Kind::Block, object),
            item,
            max_count,
            |_| false,
            |_| false,
            false,
        )
    }

    #[test]
    fn released_storage_drawers_keys_displace_guessed_tools() {
        let mut registry = Registry::default();
        registry.read(
            &serde_json::json!({
                "mod": "storagedrawers",
                "block_tools": [{
                    "storagedrawers": ["storagedrawers:drawer_key", "storagedrawers:quantify_key"]
                }]
            }),
            Kind::Block,
        );
        let drawer = "storagedrawers:oak_full_drawers_1";
        for key in ["storagedrawers:drawer_key", "storagedrawers:quantify_key"] {
            assert!(block_matches(&registry, drawer, key, 1));
        }
        assert!(!block_matches(
            &registry,
            drawer,
            "storagedrawers:unlisted_singleton",
            1
        ));
    }

    #[test]
    fn released_refined_storage_array_applies_to_every_declared_namespace() {
        let mut registry = Registry::default();
        registry.read(
            &serde_json::json!({
                "mod": "refinedstorage",
                "block_tools": [{
                    "blocks": ["refinedstorage", "extrastorage", "rsrequestify"],
                    "tools": ["refinedstorage:wrench"]
                }]
            }),
            Kind::Block,
        );
        for ns in ["refinedstorage", "extrastorage", "rsrequestify"] {
            let block = format!("{ns}:test_block");
            assert!(block_matches(&registry, &block, "refinedstorage:wrench", 1));
            assert!(!block_matches(
                &registry,
                &block,
                &format!("{ns}:unlisted_singleton"),
                1
            ));
        }
        assert!(block_matches(
            &registry,
            "unmapped:test_block",
            "unmapped:unlisted_singleton",
            1
        ));
    }

    #[test]
    fn empty_disabled_or_context_only_rules_do_not_disable_the_default() {
        let mut registry = Registry::default();
        registry.read(
            &serde_json::json!({
                "disabled": true,
                "block_tools": [{ "unmapped": ["minecraft:shears"] }]
            }),
            Kind::Block,
        );
        registry.read(
            &serde_json::json!({
                "block_tools": [
                    {"unmapped": []},
                    {"blocks": [{"type": "rail"}], "tools": ["minecraft:shears"]}
                ]
            }),
            Kind::Block,
        );
        assert!(block_matches(
            &registry,
            "unmapped:test_block",
            "unmapped:unlisted_singleton",
            1
        ));
        assert!(!block_matches(
            &registry,
            "unmapped:test_block",
            "unmapped:stackable_item",
            64
        ));
    }
}

#[cfg(test)]
mod registered_tool_tests {
    use super::*;

    fn read_with_items(registry: &mut Registry, rules: &Value, kind: Kind, _items: &[&str]) {
        registry.read(rules, kind);
    }

    fn guessed(registry: &Registry, object: &str, item: &str) -> bool {
        registry.matches((Kind::Block, object), item, 1, |_| false, |_| false, false)
    }

    #[test]
    fn missing_tool_ids_do_not_disable_the_native_namespace_fallback() {
        let mut registry = Registry::default();
        read_with_items(
            &mut registry,
            &serde_json::json!({
                "block_tools": [{
                    "warehouse": [
                        "optional:wrench",
                        {"type": "nocomponents", "item": "optional:missing_key"}
                    ]
                }]
            }),
            Kind::Block,
            &["warehouse:service_key", "unrelated:unlisted_singleton"],
        );
        assert!(guessed(
            &registry,
            "warehouse:crate",
            "warehouse:service_key"
        ));
        assert!(guessed(
            &registry,
            "unrelated:crate",
            "unrelated:unlisted_singleton"
        ));
    }

    #[test]
    fn missing_exact_item_predicates_leave_a_direct_rule_unclaimed() {
        let mut registry = Registry::default();
        read_with_items(
            &mut registry,
            &serde_json::json!({
                "block_tools": [{
                    "warehouse:crate": [{"type": "nocomponents", "item": "optional:probe"}]
                }]
            }),
            Kind::Block,
            &["warehouse:service_key"],
        );
        assert!(guessed(
            &registry,
            "warehouse:crate",
            "warehouse:service_key"
        ));
    }

    #[test]
    fn registered_items_and_tag_predicates_keep_the_declared_mapping() {
        let mut registry = Registry::default();
        read_with_items(
            &mut registry,
            &serde_json::json!({
                "block_tools": [{
                    "blocks": ["warehouse"],
                    "tools": [
                        "optional:wrench",
                        "shears",
                        {"type": "tag", "tag": "c:tools/wrench"},
                        {"type": "nocomponents", "item": "warehouse:probe"}
                    ]
                }]
            }),
            Kind::Block,
            &[
                "minecraft:shears",
                "warehouse:probe",
                "warehouse:service_key",
            ],
        );
        assert!(guessed(&registry, "warehouse:crate", "minecraft:shears"));
        assert!(!guessed(
            &registry,
            "warehouse:crate",
            "warehouse:service_key"
        ));
        assert!(!guessed(&registry, "warehouse:crate", "warehouse:probe"));
        assert!(registry.matches(
            (Kind::Block, "warehouse:crate"),
            "warehouse:probe",
            1,
            |_| false,
            |_| false,
            true
        ));
        assert!(registry.matches(
            (Kind::Block, "warehouse:crate"),
            "warehouse:service_key",
            1,
            |_| false,
            |tag| tag == "c:tools/wrench",
            false
        ));
    }
}
