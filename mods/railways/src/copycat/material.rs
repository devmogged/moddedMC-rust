use std::collections::BTreeMap;

use fastnbt::Value;
use moddedmc_api::content::Content;

use super::Compound;

const FACES: [&str; 6] = ["down", "up", "north", "south", "west", "east"];
const HORIZONTAL: [&str; 4] = ["north", "east", "south", "west"];

#[derive(Clone)]
pub(super) struct Material {
    pub(super) name: String,
    properties: BTreeMap<String, String>,
}

impl Material {
    pub(super) fn from_state(content: Content, state: u32) -> Option<Self> {
        let description = content.describe_state(state)?;
        let (name, properties) = description
            .strip_suffix(']')
            .and_then(|description| description.split_once('['))
            .unwrap_or((&description, ""));
        Some(Self {
            name: name.to_owned(),
            properties: properties
                .split(',')
                .filter_map(|pair| pair.split_once('='))
                .map(|(key, value)| (key.to_owned(), value.to_owned()))
                .collect(),
        })
    }

    pub(super) fn read(value: &Value) -> Option<Self> {
        let Value::Compound(data) = value else {
            return None;
        };
        let Value::String(name) = data.get("Name")? else {
            return None;
        };
        let properties = match data.get("Properties") {
            Some(Value::Compound(properties)) => properties
                .iter()
                .map(|(key, value)| {
                    let Value::String(value) = value else {
                        return None;
                    };
                    Some((key.clone(), value.clone()))
                })
                .collect::<Option<_>>()?,
            _ => BTreeMap::new(),
        };
        Some(Self {
            name: name.clone(),
            properties,
        })
    }

    pub(super) fn save(self) -> Value {
        let mut data = Compound::from([("Name".into(), Value::String(self.name))]);
        if !self.properties.is_empty() {
            data.insert(
                "Properties".into(),
                Value::Compound(
                    self.properties
                        .into_iter()
                        .map(|(key, value)| (key, Value::String(value)))
                        .collect(),
                ),
            );
        }
        Value::Compound(data)
    }

    pub(super) fn state(&self, content: Content) -> Option<u32> {
        if self.properties.is_empty() {
            return content.state(&self.name);
        }
        let properties = self
            .properties
            .iter()
            .map(|(key, value)| format!("{key}={value}"))
            .collect::<Vec<_>>()
            .join(",");
        content.state(&format!("{}[{properties}]", self.name))
    }

    pub(super) fn orient(&mut self, content: Content, face: u8) {
        let Some(&facing) = FACES.get(usize::from(face)) else {
            return;
        };
        let axis = ["y", "z", "x"][usize::from(face) / 2];
        self.set(content, "facing", facing);
        self.set(content, "axis", axis);
        self.set(content, "horizontal_axis", axis);
    }

    pub(super) fn cycle(&mut self, content: Content) -> Option<()> {
        if self.properties.is_empty() {
            *self = Self::from_state(content, self.state(content)?)?;
        }
        let mut up = self.clone();
        let full_facing = up.set(content, "facing", "up");
        let faces = if full_facing {
            FACES.as_slice()
        } else {
            HORIZONTAL.as_slice()
        };
        for (key, choices) in [
            ("half", ["bottom", "top"].as_slice()),
            ("facing", faces),
            ("axis", ["x", "y", "z"].as_slice()),
            ("horizontal_axis", ["x", "z"].as_slice()),
            ("lit", ["false", "true"].as_slice()),
            ("powering", ["false", "true"].as_slice()),
        ] {
            if key == "half" && self.properties.get("open").map(String::as_str) != Some("true") {
                continue;
            }
            let Some(current) = self
                .properties
                .get(key)
                .and_then(|value| choices.iter().position(|choice| *choice == value))
            else {
                continue;
            };
            for step in 1..choices.len() {
                if self.set(content, key, choices[(current + step) % choices.len()]) {
                    return Some(());
                }
            }
        }
        None
    }

    fn set(&mut self, content: Content, key: &str, value: &str) -> bool {
        let Some(field) = self.properties.get_mut(key) else {
            return false;
        };
        let old = std::mem::replace(field, value.to_owned());
        if self.state(content).is_some() {
            return true;
        }
        self.properties.insert(key.to_owned(), old);
        false
    }
}

pub(super) fn clockwise(facing: &str) -> Option<&'static str> {
    HORIZONTAL
        .iter()
        .position(|direction| *direction == facing)
        .map(|index| HORIZONTAL[(index + 1) % HORIZONTAL.len()])
}
