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
            || components.as_ref().is_some_and(|c| !c.is_object())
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
                if key == "minecraft:custom_data" {
                    let saved: HashMap<String, Value> = fastnbt::from_bytes(&readback).ok()?;
                    if saved.get("value") != Some(value) {
                        return None;
                    }
                }
            }
        }
        Some(bytes)
    }
}

pub(super) fn json_to_nbt(value: &Json) -> Option<Value> {
    match value {
        Json::Null => None,
        Json::Bool(v) => Some(Value::Byte(i8::from(*v))),
        Json::Number(n) if n.is_f64() => Some(Value::Double(n.as_f64()?)),
        Json::Number(n) => {
            let n = n.as_i64()?;
            Some(i32::try_from(n).map_or(Value::Long(n), Value::Int))
        }
        Json::String(s) => Some(Value::String(s.clone())),
        Json::Array(values) => {
            let items = values.iter().map(json_to_nbt).collect::<Option<Vec<_>>>()?;
            // NBT lists carry a single element type.
            if items
                .windows(2)
                .any(|pair| std::mem::discriminant(&pair[0]) != std::mem::discriminant(&pair[1]))
            {
                return None;
            }
            Some(Value::List(items))
        }
        Json::Object(values) => Some(Value::Compound(
            values
                .iter()
                .map(|(key, value)| Some((key.clone(), json_to_nbt(value)?)))
                .collect::<Option<_>>()?,
        )),
    }
}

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
}
