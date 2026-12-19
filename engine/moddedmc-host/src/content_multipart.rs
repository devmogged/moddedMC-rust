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
        let mut parts: Vec<Part> =
            serde_json::from_value(document.get("multipart")?.clone()).ok()?;
        if !(1..=64).contains(&parts.len()) {
            return None;
        }
        // Released blockstates also express cardinal rotations with signed angles.
        // Keep one canonical form for the fixed display transform below.
        for part in &mut parts {
            for angle in [&mut part.apply.x, &mut part.apply.y] {
                if !(-360..=360).contains(angle) || *angle % 90 != 0 {
                    return None;
                }
                *angle = angle.rem_euclid(360);
            }
        }
        Some(Self { parts })
    }

    pub fn flags(&self, properties: pumpkin_data::content::StateProperties<'_>) -> u64 {
        self.parts
            .iter()
            .enumerate()
            .filter(|(_, part)| part.matches(properties))
            .fold(0, |flags, (index, _)| flags | (1 << index))
    }
}

impl Part {
    fn matches(&self, properties: pumpkin_data::content::StateProperties<'_>) -> bool {
        self.when
            .as_ref()
            .is_none_or(|condition| condition.matches(properties))
    }
}

impl Condition {
    fn matches(&self, properties: pumpkin_data::content::StateProperties<'_>) -> bool {
        match self {
            Self::Group(Group::Any(conditions)) => conditions
                .iter()
                .any(|condition| condition.matches(properties)),
            Self::Group(Group::All(conditions)) => conditions
                .iter()
                .all(|condition| condition.matches(properties)),
            Self::Properties(required) => required.iter().all(|(key, values)| {
                properties
                    .get(key.as_str())
                    .is_some_and(|actual| match values {
                        Values::Alternatives(values) => {
                            values.split('|').any(|value| value == actual)
                        }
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
    use super::{Multipart, fixed_angles};
    use std::io::{Error, Result};

    #[test]
    fn signed_cardinal_layers_match_their_canonical_rotations() -> Result<()> {
        let signed = br#"{"multipart":[{"apply":{"model":"demo:block/open","x":-90,"y":-180}}]}"#;
        let canonical = br#"{"multipart":[{"apply":{"model":"demo:block/open","x":270,"y":180}}]}"#;
        let angles = |json: &[u8]| {
            let multipart = Multipart::read(json)?;
            let part = &multipart.parts.first()?.apply;
            Some((part.x, part.y))
        };
        let (x, y) = angles(signed).ok_or_else(|| Error::other("valid signed cardinal"))?;
        let (canonical_x, canonical_y) =
            angles(canonical).ok_or_else(|| Error::other("valid canonical rotation"))?;
        assert_eq!((x, y), (270, 180));
        assert_eq!(fixed_angles(x, y), fixed_angles(canonical_x, canonical_y));
        Ok(())
    }

    #[test]
    fn fractional_and_noncardinal_rotations_stay_out_of_the_pack() {
        for invalid in [-45.0, 45.0, 90.5, 450.0] {
            let json = format!(
                r#"{{"multipart":[{{"apply":{{"model":"demo:block/open","x":{invalid}}}}}]}}"#
            );
            assert!(
                Multipart::read(json.as_bytes()).is_none(),
                "{invalid} was accepted"
            );
        }
    }
}
