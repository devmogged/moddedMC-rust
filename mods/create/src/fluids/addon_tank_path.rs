//! Small NBT path reader/writer for add-on SmartFluidTankBehaviour storage.
use std::collections::HashMap;

use fastnbt::Value;

type Tag = HashMap<String, Value>;

#[derive(Clone, Debug, PartialEq, Eq)]
enum Part {
    Key(String),
    Index(usize),
}

fn parse(path: &str) -> Option<Vec<Part>> {
    if path.is_empty() || path.len() > 128 {
        return None;
    }
    let mut parts = Vec::new();
    for segment in path.split('.') {
        if segment.is_empty() {
            return None;
        }
        if let Some(open) = segment.find('[') {
            let close = segment.strip_suffix(']')?.len();
            if close <= open || segment[open + 1..close].contains('[') {
                return None;
            }
            let key = &segment[..open];
            if key.is_empty() || !key.bytes().all(key_byte) {
                return None;
            }
            let index = segment[open + 1..close].parse::<usize>().ok()?;
            if index > 255 {
                return None;
            }
            parts.push(Part::Key(key.to_owned()));
            parts.push(Part::Index(index));
        } else {
            if !segment.bytes().all(key_byte) {
                return None;
            }
            parts.push(Part::Key(segment.to_owned()));
        }
    }
    matches!(parts.first(), Some(Part::Key(root)) if !matches!(root.as_str(), "id" | "x" | "y" | "z" | "PumpkinCustomData"))
        .then_some(parts)
}

fn key_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

pub(super) fn valid(path: &str) -> bool {
    parse(path).is_some()
}

pub(super) fn get<'a>(root: &'a Tag, path: &str) -> Option<&'a Value> {
    let parts = parse(path)?;
    let mut current: Option<&'a Value> = None;
    for (index, part) in parts.iter().enumerate() {
        current = Some(match (index, part) {
            (0, Part::Key(key)) => root.get(key)?,
            (_, Part::Key(key)) => match current? {
                Value::Compound(map) => map.get(key)?,
                _ => return None,
            },
            (_, Part::Index(index)) => match current? {
                Value::List(list) => list.get(*index)?,
                _ => return None,
            },
        });
    }
    current
}

fn empty_for(next: Option<&Part>) -> Value {
    match next {
        Some(Part::Index(_)) => Value::List(Vec::new()),
        _ => Value::Compound(Tag::new()),
    }
}

fn set_nested(current: &mut Value, parts: &[Part], value: Value) -> Option<()> {
    let (part, rest) = parts.split_first()?;
    match part {
        Part::Key(key) => {
            let Value::Compound(map) = current else {
                return None;
            };
            if rest.is_empty() {
                map.insert(key.clone(), value);
                return Some(());
            }
            let child = map
                .entry(key.clone())
                .or_insert_with(|| empty_for(rest.first()));
            set_nested(child, rest, value)
        }
        Part::Index(index) => {
            let Value::List(list) = current else {
                return None;
            };
            while list.len() <= *index {
                list.push(empty_for(rest.first()));
            }
            if rest.is_empty() {
                list[*index] = value;
                Some(())
            } else {
                set_nested(&mut list[*index], rest, value)
            }
        }
    }
}

pub(super) fn set(root: &mut Tag, path: &str, value: Value) -> Option<()> {
    let parts = parse(path)?;
    let (Part::Key(key), rest) = parts.split_first()? else {
        return None;
    };
    if rest.is_empty() {
        root.insert(key.clone(), value);
        return Some(());
    }
    let child = root
        .entry(key.clone())
        .or_insert_with(|| empty_for(rest.first()));
    set_nested(child, rest, value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_only_bounded_compound_and_list_paths() {
        assert!(valid("TankContent"));
        assert!(valid("Tanks[0].TankContent"));
        assert!(valid("Behaviours[3].Tanks[0].TankContent"));
        assert!(!valid(""));
        assert!(!valid("Tanks[-1].TankContent"));
        assert!(!valid("Tanks[256].TankContent"));
        assert!(!valid("Tanks[].TankContent"));
        assert!(!valid("Tanks[0]."));
        assert!(!valid("id"));
    }

    #[test]
    fn creates_and_reads_nested_paths_without_replacing_siblings() {
        let mut root = Tag::new();
        set(
            &mut root,
            "Tanks[0].TankContent",
            Value::Compound(Tag::from([("Fluid".into(), Value::Int(9))])),
        )
        .unwrap();
        assert_eq!(
            get(&root, "Tanks[0].TankContent"),
            Some(&Value::Compound(Tag::from([(
                "Fluid".into(),
                Value::Int(9)
            )])))
        );
        set(&mut root, "Tanks[0].Level", Value::Int(3)).unwrap();
        assert_eq!(get(&root, "Tanks[0].Level"), Some(&Value::Int(3)));
    }
}
