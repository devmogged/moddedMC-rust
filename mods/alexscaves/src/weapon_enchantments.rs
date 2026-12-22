//! The weapon stack as seen by item-use, equipment and persistent projectiles.

use std::collections::HashMap;

use fastnbt::Value;

#[derive(Default)]
pub(crate) struct Levels<'a>(Option<&'a HashMap<String, Value>>);

impl<'a> Levels<'a> {
    pub(crate) fn from_stack(stack: &'a HashMap<String, Value>) -> Self {
        let Some(Value::Compound(components)) = stack.get("components") else {
            return Self::default();
        };
        let Some(Value::Compound(enchantments)) = components.get("minecraft:enchantments") else {
            return Self::default();
        };
        Self(Some(match enchantments.get("levels") {
            Some(Value::Compound(levels)) => levels,
            _ => enchantments,
        }))
    }

    pub(crate) fn level(&self, id: &str, max: u8) -> u8 {
        let level = match self.0.and_then(|levels| levels.get(id)) {
            Some(Value::Byte(level)) => i32::from(*level),
            Some(Value::Short(level)) => i32::from(*level),
            Some(Value::Int(level)) => *level,
            _ => return 0,
        };
        level.clamp(0, i32::from(max)) as u8
    }
}

pub(crate) fn level_in_archive(archive: &[u8], id: &str) -> i32 {
    fastnbt::from_bytes::<HashMap<String, Value>>(archive)
        .ok()
        .map_or(0, |stack| {
            i32::from(Levels::from_stack(&stack).level(id, u8::MAX))
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_reader_accepts_current_and_retained_legacy_stacks() {
        let enchants = HashMap::from([
            ("alexscaves:herd_phalanx".into(), Value::Byte(3)),
            ("alexscaves:charting_call".into(), Value::Short(8)),
            ("alexscaves:soak_seeking".into(), Value::Int(-1)),
            ("alexscaves:triple_splash".into(), Value::Int(1)),
        ]);
        for components in [
            enchants.clone(),
            HashMap::from([("levels".into(), Value::Compound(enchants.clone()))]),
        ] {
            let stack = HashMap::from([(
                "components".into(),
                Value::Compound(HashMap::from([(
                    "minecraft:enchantments".into(),
                    Value::Compound(components),
                )])),
            )]);
            let levels = Levels::from_stack(&stack);
            assert_eq!(levels.level("alexscaves:herd_phalanx", 3), 3);
            assert_eq!(levels.level("alexscaves:charting_call", 4), 4);
            assert_eq!(levels.level("alexscaves:soak_seeking", u8::MAX), 0);
            assert_eq!(levels.level("alexscaves:triple_splash", 1), 1);
            assert_eq!(levels.level("minecraft:sharpness", 5), 0);
            let archive = fastnbt::to_bytes(&stack).unwrap();
            assert_eq!(level_in_archive(&archive, "alexscaves:herd_phalanx"), 3);
        }
        assert_eq!(level_in_archive(b"invalid", "alexscaves:herd_phalanx"), 0);
    }
}
