//! Shared Create-style processing results: flat items or wrapped item stacks.
//! Reject ambiguous data instead of silently dropping a count or patch.
use std::collections::HashMap;

use fastnbt::Value;
use moddedmc_api::stacks::ItemStacks;
use serde_json::Value as Json;

#[derive(Debug, serde::Serialize)]
pub(super) struct ProcessingOutput {
    pub id: String,
    count: u32,
    pub chance: f32,
    #[serde(skip_serializing_if = "Option::is_none")]
    components: Option<Json>,
}

fn custom_data_key(key: &str) -> bool {
    matches!(key, "minecraft:custom_data" | "custom_data")
}

fn max_stack_size_key(key: &str) -> bool {
    matches!(key, "minecraft:max_stack_size" | "max_stack_size")
}

/// The literal stack limit must survive the native i32-to-u8 decoder without
/// normalization. The vanilla saved-stack limit is 99, not 255.
fn valid_stack_limit(patch: &Json, count: u64) -> bool {
    let Some(fields) = patch.as_object() else {
        return false;
    };
    let mut seen = false;
    for (key, value) in fields {
        if !max_stack_size_key(key) {
            continue;
        }
        if seen
            || fields.contains_key("!minecraft:max_stack_size")
            || fields.contains_key("!max_stack_size")
            || !value
                .as_u64()
                .is_some_and(|limit| (1..=99).contains(&limit) && count <= limit)
        {
            return false;
        }
        seen = true;
    }
    true
}

/// Both accepted names resolve to one native component. A duplicate patch
/// can have a different effective value from the later saved value.
fn valid_custom_data(patch: &Json) -> bool {
    let Some(fields) = patch.as_object() else {
        return false;
    };
    let mut seen = false;
    for (key, value) in fields {
        if !custom_data_key(key) {
            continue;
        }
        if seen
            || fields.contains_key("!minecraft:custom_data")
            || fields.contains_key("!custom_data")
            || !value.is_object()
        {
            return false;
        }
        seen = true;
    }
    true
}

/// The native component registry accepts a qualified name or its generated
/// bare alias (including slash-to-underscore variants). Two positive patch
/// entries for one identity can otherwise read the first value and save the
/// last. Removal-only entries keep their existing parser policy.
fn distinct_component_aliases(patch: &Json) -> bool {
    let Some(fields) = patch.as_object() else {
        return false;
    };
    for key in fields.keys() {
        let (name, removed) = key
            .strip_prefix('!')
            .map_or((key.as_str(), false), |name| (name, true));
        if !removed && fields.contains_key(&format!("!{name}")) {
            return false;
        }
        let Some(canonical) = name.strip_prefix("minecraft:") else {
            continue;
        };
        // Compare only the qualified name to its bare codegen spelling, not
        // two different qualified component IDs or a foreign namespace.
        if canonical.is_empty() || canonical.contains(':') || canonical.starts_with('!') {
            continue;
        }
        let alias = canonical.replace('/', "_");
        if fields.contains_key(&alias) || (!removed && fields.contains_key(&format!("!{alias}"))) {
            return false;
        }
    }
    true
}

fn custom_model_data_preserved(expected: &Value, saved: &Value) -> bool {
    let (Value::Compound(expected), Value::Compound(saved)) = (expected, saved) else {
        return false;
    };
    // The native codec writes all four lists even when they were omitted.
    // It can silently discard entries with the wrong NBT element type.
    let keys = ["floats", "flags", "strings", "colors"];
    if expected.keys().any(|key| !keys.contains(&key.as_str())) || saved.len() != keys.len() {
        return false;
    }
    let empty = Value::List(Vec::new());
    keys.into_iter().all(|key| {
        let authored = expected.get(key).unwrap_or(&empty);
        matches!(authored, Value::List(_)) && saved.get(key) == Some(authored)
    })
}

fn component_preserved(key: &str, expected: &Value, readback: &[u8]) -> bool {
    // Keep the existing policy for other component codecs. These literal
    // values have a known saved-NBT representation.
    let custom_model_data = matches!(key, "minecraft:custom_model_data" | "custom_model_data");
    if !custom_data_key(key) && !max_stack_size_key(key) && !custom_model_data {
        return true;
    }
    let Ok(saved) = fastnbt::from_bytes::<HashMap<String, Value>>(readback) else {
        return false;
    };
    if custom_model_data {
        saved
            .get("value")
            .is_some_and(|value| custom_model_data_preserved(expected, value))
    } else {
        saved.get("value") == Some(expected)
    }
}

impl ProcessingOutput {
    pub fn parse(raw: &Json) -> Option<Self> {
        let mut fields = raw.as_object()?.clone();
        if let Some(wrapped) = fields.remove("item") {
            if fields.contains_key("id") {
                return None;
            }
            match wrapped {
                Json::String(id) => {
                    fields.insert("id".into(), Json::String(id));
                }
                Json::Object(item) => {
                    for (key, value) in item {
                        if !matches!(key.as_str(), "id" | "count" | "components")
                            || fields.insert(key, value).is_some()
                        {
                            return None;
                        }
                    }
                }
                _ => return None,
            }
        }
        let id = fields.remove("id")?;
        let id = id.as_str()?;
        let count = fields.remove("count").map_or(Some(1), |n| n.as_u64())?;
        let chance = fields.remove("chance").map_or(Some(1.0), |p| p.as_f64())?;
        let components = fields.remove("components");
        if !fields.is_empty()
            || id.is_empty()
            || matches!(id, "air" | "minecraft:air")
            || !(1..=99).contains(&count)
            || !(0.0..=1.0).contains(&chance)
            || components.as_ref().is_some_and(|c| {
                !valid_stack_limit(c, count)
                    || !valid_custom_data(c)
                    || !distinct_component_aliases(c)
            })
        {
            return None;
        }
        Some(Self {
            id: if id.contains(':') {
                id.into()
            } else {
                format!("minecraft:{id}")
            },
            count: count as u32,
            chance: chance as f32,
            components,
        })
    }

    fn fields(&self) -> Option<HashMap<String, Value>> {
        let mut fields = HashMap::from([
            ("id".into(), Value::String(self.id.clone())),
            ("count".into(), Value::Int(self.count as i32)),
        ]);
        if let Some(components) = &self.components {
            fields.insert("components".into(), json_to_nbt(components)?);
        }
        Some(fields)
    }

    /// Preflight the full stack once when a resource generation is loaded.
    /// A failed lookup must not turn into a missing drop after the debit.
    pub fn encode(&self, stacks: ItemStacks) -> Option<Vec<u8>> {
        let fields = self.fields()?;
        let bytes = fastnbt::to_bytes(&fields).ok()?;
        let info = stacks.info(&bytes)?;
        if info.count != self.count || self.count > info.max_count {
            return None;
        }
        if let Some(Value::Compound(patch)) = fields.get("components") {
            for (key, value) in patch {
                let readback = stacks.component(&bytes, key)?;
                if !component_preserved(key, value, &readback) {
                    return None;
                }
            }
        }
        Some(bytes)
    }
}

pub(super) use moddedmc_processing_ingredients::json_to_nbt;

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn flat_and_wrapped_results_retain_count_and_nested_data() {
        let patch = json!({"minecraft:custom_data":{"Marker":2688, "flags":[true,false], "wide":4294967297u64}});
        let flat = json!({"id":"minecraft:gold_ingot","count":2,"components":patch});
        let expected = ProcessingOutput::parse(&flat).unwrap().fields().unwrap();
        for result in [
            json!({"item":flat}),
            json!({"item":"gold_ingot","count":2,"components":patch}),
        ] {
            let fields = ProcessingOutput::parse(&result).unwrap().fields().unwrap();
            let bytes = fastnbt::to_bytes(&fields).unwrap();
            assert_eq!(
                fastnbt::from_bytes::<HashMap<String, Value>>(&bytes).unwrap(),
                expected
            );
        }
    }

    #[test]
    fn invalid_output_fields_never_default_or_disappear() {
        for raw in [
            json!({"item":"stone","id":"diamond"}),
            json!({"item":{"id":"stone","count":2},"count":1}),
            json!({"item":"stone","count":"2"}),
            json!({"item":"stone","count":100}),
            json!({"item":"stone","chance":true}),
            json!({"item":"stone","chance":1.000000001}),
            json!({"item":"stone","amount":12}),
            json!({"item":"stone","components":[]}),
            json!({"item":"stone","components":{"minecraft:custom_data":{"nested":null}}}),
            json!({"item":"stone","components":{"minecraft:custom_data":{"bad":[1,"two"]}}}),
            json!({"item":"stone","components":{"minecraft:custom_data":{"wide":u64::MAX}}}),
        ] {
            assert!(
                ProcessingOutput::parse(&raw)
                    .and_then(|o| o.fields())
                    .is_none(),
                "{raw}"
            );
        }
    }

    #[test]
    fn custom_data_aliases_preserve_one_literal_compound() {
        let marker = json!({"Mark":2688, "Wide":4294967297u64});
        let actual = |value| fastnbt::to_bytes(&HashMap::from([("value", value)])).unwrap();
        for key in ["minecraft:custom_data", "custom_data"] {
            let raw = json!({"item":"paper","components":{(key):marker}});
            let fields = ProcessingOutput::parse(&raw).unwrap().fields().unwrap();
            let Value::Compound(parts) = &fields["components"] else {
                panic!("expected the authored component patch");
            };
            let expected = fastnbt::nbt!({"Mark":2688i32, "Wide":4294967297i64});
            assert_eq!(parts[key], expected);
            assert!(component_preserved(
                key,
                &expected,
                &actual(expected.clone())
            ));
            let wrong = actual(fastnbt::nbt!({"Mark":9i32}));
            assert!(!component_preserved(key, &expected, &wrong));
            assert!(!component_preserved(key, &expected, b"bad NBT"));
            let raw = json!({"item":"paper","components":{(key):1}});
            assert!(ProcessingOutput::parse(&raw).is_none());
        }

        for patch in [
            json!({"minecraft:custom_data":{"Mark":1},"custom_data":{"Mark":2}}),
            json!({"minecraft:custom_data":{"Mark":1},"custom_data":{"Mark":1}}),
            json!({"minecraft:custom_data":{"Mark":1},"!custom_data":{}}),
            json!({"custom_data":{"Mark":1},"!minecraft:custom_data":{}}),
            json!({"custom_data":{"Mark":1},"!custom_data":{}}),
            json!({"minecraft:custom_data":{"Mark":1},"!minecraft:custom_data":{}}),
        ] {
            let raw = json!({"item":"paper","components":patch});
            assert!(ProcessingOutput::parse(&raw).is_none(), "{raw}");
        }
        // Do not change the existing removal-only or unrelated codec policy.
        for patch in [
            json!({"!custom_data":{}}),
            json!({"!minecraft:custom_data":{}}),
            json!({"minecraft:custom_name":{"text":"Test"}}),
        ] {
            let raw = json!({"item":"paper","components":patch});
            assert!(ProcessingOutput::parse(&raw).is_some());
        }
    }

    #[test]
    fn literal_stack_limit_is_bounded_and_unchanged_before_recipe_admission() {
        for key in ["minecraft:max_stack_size", "max_stack_size"] {
            for limit in [1, 64, 99] {
                let raw = json!({"item":"paper","count":limit,
                    "components":{(key):limit,"minecraft:custom_data":{"Mark":2688}}});
                let fields = ProcessingOutput::parse(&raw).unwrap().fields().unwrap();
                let Value::Compound(parts) = &fields["components"] else {
                    panic!("expected the authored component patch");
                };
                assert_eq!(parts[key], Value::Int(limit));
                let mark = fastnbt::nbt!({"Mark":2688i32});
                assert_eq!(parts["minecraft:custom_data"], mark);
                assert_eq!(fields["count"], Value::Int(limit));
            }
            for bad in [
                json!(0),
                json!(-255),
                json!(100),
                json!(257), // Native u8 conversion would turn this into 1.
                json!(1.0),
                json!(true),
                json!("1"),
                Json::Null,
            ] {
                let raw = json!({"item":"paper","components":{(key):bad}});
                assert!(ProcessingOutput::parse(&raw).is_none(), "{raw}");
            }
            let raw = json!({"item":"paper","count":2,"components":{(key):1}});
            assert!(ProcessingOutput::parse(&raw).is_none());
        }
        for patch in [
            json!({"minecraft:max_stack_size":1,"max_stack_size":1}),
            json!({"minecraft:max_stack_size":1,"max_stack_size":64}),
            json!({"minecraft:max_stack_size":1,"!max_stack_size":{}}),
            json!({"max_stack_size":1,"!minecraft:max_stack_size":{}}),
        ] {
            let raw = json!({"item":"paper","components":patch});
            assert!(ProcessingOutput::parse(&raw).is_none());
        }
    }

    #[test]
    fn positive_component_aliases_cannot_have_two_native_patch_entries() {
        for patch in [
            json!({"minecraft:damage":1,"damage":2}),
            json!({"minecraft:damage":1,"damage":1}),
            json!({"minecraft:custom_name":"First","custom_name":"Second"}),
            json!({"minecraft:wolf/variant":"minecraft:pale","wolf_variant":"minecraft:ashen"}),
            json!({"minecraft:wolf/variant":"minecraft:pale","!wolf_variant":{}}),
            json!({"!minecraft:wolf/variant":{},"wolf_variant":"minecraft:pale"}),
            json!({"minecraft:damage":1,"!damage":{}}),
            json!({"damage":1,"!minecraft:damage":{}}),
            json!({"damage":1,"!damage":{}}),
            json!({"minecraft:damage":1,"!minecraft:damage":{}}),
        ] {
            let raw = json!({"item":"paper","components":patch});
            assert!(ProcessingOutput::parse(&raw).is_none(), "{raw}");
        }
        // Each existing spelling and distinct native component is still
        // carried into the same authored NBT. This is parser admission, not
        // a claim that an arbitrary component codec is supported by the host.
        for patch in [
            json!({"minecraft:damage":2,"minecraft:max_damage":20}),
            json!({"damage":2,"minecraft:max_damage":20}),
            json!({"minecraft:wolf/variant":"minecraft:pale"}),
            json!({"wolf_variant":"minecraft:pale"}),
            json!({"!minecraft:wolf/variant":{},"!wolf_variant":{}}),
            json!({"!minecraft:unknown":{},"!unknown":{}}),
            json!({"minecraft:unknown/field":{},"minecraft:unknown_field":{}}),
            json!({"demo:damage":1,"damage":2}),
        ] {
            let raw = json!({"item":"paper","components":patch});
            let fields = ProcessingOutput::parse(&raw).unwrap().fields().unwrap();
            assert_eq!(fields["components"], json_to_nbt(&patch).unwrap(), "{raw}");
        }
    }

    #[test]
    fn stack_limit_requires_exact_effective_int_not_component_presence() {
        let actual = |value| fastnbt::to_bytes(&HashMap::from([("value", value)])).unwrap();
        let expected = Value::Int(64);
        let one = actual(Value::Int(1));
        for key in ["minecraft:max_stack_size", "max_stack_size"] {
            assert!(component_preserved(
                key,
                &expected,
                &actual(expected.clone())
            ));
            assert!(!component_preserved(key, &Value::Int(257), &one));
            for wrong in [&one[..], &actual(Value::Byte(64)), b"invalid"] {
                assert!(!component_preserved(key, &expected, wrong));
            }
        }
        // Custom data retains the prior exact comparison; the other codecs
        // still use their existing native presence check.
        assert!(!component_preserved(
            "minecraft:custom_data",
            &expected,
            &one
        ));
        assert!(component_preserved(
            "minecraft:custom_name",
            &expected,
            &one
        ));
    }

    #[test]
    fn custom_model_data_requires_the_authored_lists_to_survive_native_readback() {
        let authored = |key: &str, value| {
            let raw = json!({"item":"paper","components":{(key):value}});
            let fields = ProcessingOutput::parse(&raw).unwrap().fields().unwrap();
            let Value::Compound(patch) = &fields["components"] else {
                panic!("expected a component patch");
            };
            patch[key].clone()
        };
        let native = |value| fastnbt::to_bytes(&HashMap::from([("value", value)])).unwrap();
        let empty = json_to_nbt(&json!({"floats":[],"flags":[],"strings":[],"colors":[]})).unwrap();
        let populated = json_to_nbt(&json!({
            "floats":[], "flags":[true,false], "strings":["b","a"], "colors":[-1,16711935]
        }))
        .unwrap();
        for key in ["minecraft:custom_model_data", "custom_model_data"] {
            for value in [json!({}), json!({"floats":[],"strings":[]})] {
                assert!(component_preserved(
                    key,
                    &authored(key, value),
                    &native(empty.clone())
                ));
            }
            let value = authored(
                key,
                json!({"flags":[true,false],"strings":["b","a"],"colors":[-1,16711935]}),
            );
            assert!(component_preserved(key, &value, &native(populated.clone())));

            // Numeric JSON floats lower to Doubles (or Ints), not the Float
            // tags the native reader needs. Presence of an empty component
            // must not be enough to admit the recipe.
            let decimal = authored(key, json!({"floats":[1.25]}));
            let Value::Compound(fields) = &decimal else {
                panic!("expected an authored model-data compound");
            };
            assert_eq!(fields["floats"], Value::List(vec![Value::Double(1.25)]));
            for value in [
                json!({"floats":[1.25]}),
                json!({"floats":[1]}),
                json!({"flags":[1]}),
                json!({"strings":[1]}),
                json!({"colors":["red"]}),
                json!({"strings":"wrong type"}),
                json!({"unknown":[]}),
                json!(1),
            ] {
                assert!(!component_preserved(
                    key,
                    &authored(key, value),
                    &native(empty.clone())
                ));
            }
            for value in [
                json!({"flags":[true]}),
                json!({"flags":[false,true],"strings":["b","a"],"colors":[-1,16711935]}),
                json!({"flags":[true,false],"strings":["a","b"],"colors":[-1,16711935]}),
                json!({"flags":[true,false],"strings":["b","a"],"colors":[16711935,-1]}),
            ] {
                assert!(!component_preserved(
                    key,
                    &authored(key, value),
                    &native(populated.clone())
                ));
            }
            assert!(!component_preserved(key, &value, b"invalid"));
            assert!(!component_preserved(
                key,
                &value,
                &native(Value::Compound(HashMap::new()))
            ));
        }
    }
}
