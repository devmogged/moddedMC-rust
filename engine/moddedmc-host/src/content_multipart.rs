//! Project a release blockstate's multipart conditions onto one item display.
use std::collections::BTreeMap;

use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Deserialize)]
pub struct Multipart {
    pub parts: Vec<Part>,
}

#[derive(Deserialize)]
pub struct Part {
    when: Option<Condition>,
    pub apply: ModelVariant,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Condition {
    Group(Group),
    Properties(BTreeMap<String, Values>),
}

#[derive(Deserialize)]
enum Group {
    #[serde(rename = "OR")]
    Any(Vec<Condition>),
    #[serde(rename = "AND")]
    All(Vec<Condition>),
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Values {
    Alternatives(String),
    Boolean(bool),
}

#[derive(Deserialize)]
pub struct ModelVariant {
    pub model: String,
    #[serde(default)]
    pub x: i16,
    #[serde(default)]
    pub y: i16,
    #[serde(default)]
    pub uvlock: bool,
}

impl Multipart {
    pub fn read(bytes: &[u8]) -> Option<Self> {
        let document: Value = serde_json::from_slice(bytes).ok()?;
        let parts: Vec<Part> = serde_json::from_value(document.get("multipart")?.clone()).ok()?;
        if !(1..=64).contains(&parts.len())
            || parts.iter().any(|part| {
                ![0, 90, 180, 270].contains(&part.apply.x)
                    || ![0, 90, 180, 270].contains(&part.apply.y)
            })
        {
            return None;
        }
        Some(Self { parts })
    }

    pub fn flags(&self, properties: &BTreeMap<String, String>) -> u64 {
        self.parts
            .iter()
            .enumerate()
            .filter(|(_, part)| part.matches(properties))
            .fold(0, |flags, (index, _)| flags | (1 << index))
    }
}

impl Part {
    fn matches(&self, properties: &BTreeMap<String, String>) -> bool {
        self.when
            .as_ref()
            .is_none_or(|condition| condition.matches(properties))
    }
}

impl Condition {
    fn matches(&self, properties: &BTreeMap<String, String>) -> bool {
        match self {
            Self::Group(Group::Any(conditions)) => conditions
                .iter()
                .any(|condition| condition.matches(properties)),
            Self::Group(Group::All(conditions)) => conditions
                .iter()
                .all(|condition| condition.matches(properties)),
            Self::Properties(required) => required.iter().all(|(key, values)| {
                properties.get(key).is_some_and(|actual| match values {
                    Values::Alternatives(values) => values.split('|').any(|value| value == actual),
                    Values::Boolean(value) => actual == if *value { "true" } else { "false" },
                })
            }),
        }
    }
}

pub fn item_model(parts: &[String], tints: &[Value]) -> Value {
    let models: Vec<_> = parts
        .iter()
        .enumerate()
        .map(|(index, id)| {
            let mut model = json!({"type": "minecraft:model", "model": id});
            if !tints.is_empty() {
                model["tints"] = json!(tints);
            }
            json!({
                "type": "minecraft:condition",
                "property": "minecraft:custom_model_data",
                "index": index,
                "on_true": model,
                "on_false": {"type": "minecraft:empty"},
            })
        })
        .collect();
    json!({"model": {"type": "minecraft:composite", "models": models}})
}

// Blockstates rotate X before Y, while the fixed item transform uses XYZ Euler angles.
pub fn fixed_angles(x: i16, y: i16) -> [f64; 3] {
    let (sx, cx) = (-f64::from(x).to_radians()).sin_cos();
    let (sy, cy) = (-f64::from(y).to_radians()).sin_cos();
    let sin_y = (sy * cx).clamp(-1.0, 1.0);
    let rotation = if sin_y.abs() > 1.0 - f64::EPSILON {
        [(cy * sx).atan2(cx), sin_y.asin(), 0.0]
    } else {
        [sx.atan2(cy * cx), sin_y.asin(), (-sy * sx).atan2(cy)]
    };
    rotation.map(|value| value.to_degrees().round())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fixed_rotations_preserve_the_order_of_quarter_turns() {
        assert_eq!(fixed_angles(90, 90), [-90.0, 0.0, -90.0]);
        assert_eq!(fixed_angles(90, 0), [-90.0, 0.0, 0.0]);
        assert_eq!(fixed_angles(0, 90), [0.0, -90.0, 0.0]);
    }

    #[test]
    fn grouped_boolean_conditions_select_each_model_at_most_once() -> Result<(), &'static str> {
        let parts = Multipart::read(
            br#"{"multipart":[
            {"apply":{"model":"test:block/glass"}},
            {"when":{"north":true},"apply":{"model":"test:block/side"}},
            {"when":{"AND":[{"north":false},{"OR":[{"south":false},{"up":true}]}]},
            "apply":{"model":"test:block/center"}}
        ]}"#,
        )
        .ok_or("invalid multipart blockstate")?;
        let flags = |north: &str, south: &str, up: &str| {
            let state = [("north", north), ("south", south), ("up", up)]
                .map(|(key, value)| (key.to_owned(), value.to_owned()))
                .into();
            parts.flags(&state)
        };
        assert_eq!(flags("true", "false", "true"), 0b011);
        assert_eq!(flags("false", "false", "true"), 0b101);
        assert_eq!(flags("false", "true", "false"), 0b001);
        Ok(())
    }

    #[test]
    fn a_wet_vertical_post_selects_its_body_and_only_the_connected_parts()
    -> Result<(), &'static str> {
        let parts = Multipart::read(
            br#"{"multipart":[
            {"when":{"axis":"y"},"apply":{"model":"test:block/post"}},
            {"when":{"axis":"x|z"},"apply":{"model":"test:block/post","x":90}},
            {"when":{"connect_up":"chain"},"apply":{"model":"test:block/chain"}},
            {"when":{"connect_north":"other_post"},"apply":{"model":"test:block/arm","x":90}},
            {"when":{"connect_north":"chain"},"apply":{"model":"test:block/chain","x":90}}
        ]}"#,
        )
        .ok_or("invalid multipart blockstate")?;
        let state = [
            ("axis", "y"),
            ("connect_up", "chain"),
            ("connect_north", "other_post"),
            ("waterlogged", "true"),
        ]
        .map(|(key, value)| (key.to_owned(), value.to_owned()))
        .into();
        assert_eq!(parts.flags(&state), 0b01101);
        Ok(())
    }
}
