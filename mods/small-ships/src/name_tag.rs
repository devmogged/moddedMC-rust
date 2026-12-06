//! Ship naming through the existing held-stack/actor transaction.
use crate::{Interfaces, ship::Ship};
use fastnbt::Value;
use moddedmc_api::{
    entities::Entity,
    interaction::{UseMob, UseResult},
};
use std::collections::HashMap;

// Ship.java:377-380 initializes the custom name from the capitalized hull ID.
pub(crate) fn published_name(ship: &Ship) -> Option<String> {
    if let Some(name) = &ship.custom_name {
        return Some(name.clone());
    }
    let mut name = if let Some(id) = &ship.addon_id {
        id.split_once(':')?.1.replace(['_', '/'], " ")
    } else {
        crate::ship::TYPES.get(ship.kind)?.to_string()
    };
    name.get_mut(..1)?.make_ascii_uppercase();
    Some(serde_json::json!({"text": name}).to_string())
}

fn component(value: &Value, depth: u8) -> Option<serde_json::Value> {
    if depth > 32 {
        return None;
    }
    Some(match value {
        Value::String(text) => serde_json::json!(text),
        Value::Compound(fields) => {
            let mut result = serde_json::Map::new();
            for (key, value) in fields {
                let child = match (key.as_str(), value) {
                    (
                        "bold" | "italic" | "underlined" | "strikethrough" | "obfuscated",
                        Value::Byte(flag),
                    ) => serde_json::json!(*flag != 0),
                    _ => component(value, depth + 1)?,
                };
                result.insert(key.clone(), child);
            }
            serde_json::Value::Object(result)
        }
        Value::List(values) => serde_json::Value::Array(
            values
                .iter()
                .map(|v| component(v, depth + 1))
                .collect::<Option<Vec<_>>>()?,
        ),
        Value::Byte(n) => serde_json::json!(n),
        Value::Short(n) => serde_json::json!(n),
        Value::Int(n) => serde_json::json!(n),
        Value::Long(n) => serde_json::json!(n),
        Value::Float(n) => serde_json::json!(n),
        Value::Double(n) => serde_json::json!(n),
        _ => return None,
    })
}

pub(crate) fn tag_name(stack: &HashMap<String, Value>) -> Option<String> {
    if !matches!(stack.get("id"), Some(Value::String(id)) if id == "minecraft:name_tag") {
        return None;
    }
    let Value::Compound(components) = stack.get("components")? else {
        return None;
    };
    let value = components.get("minecraft:custom_name")?;
    if !matches!(
        value,
        Value::String(_) | Value::Compound(_) | Value::List(_)
    ) {
        return None;
    }
    let name = serde_json::to_string(&component(value, 0)?).ok()?;
    (name.len() <= 4096).then_some(name)
}

// Ship.java:1225-1249: unlocked ships can be named regardless of sinking state.
fn apply_name(ship: &mut Ship, name: &str) -> bool {
    if !ship.valid() {
        return false;
    }
    ship.custom_name = Some(name.to_owned());
    true
}

// The actor-use callback has already checked the dockyard lock.
pub(crate) fn rename(api: &Interfaces, ctx: &UseMob<'_>, actor: Entity<'_>) -> UseResult {
    if !ctx.main_hand || ctx.stack.count() == 0 {
        return UseResult::Pass;
    }
    let Some(before_hand) = ctx.stack.read() else {
        return UseResult::Pass;
    };
    let Ok(mut stack) = fastnbt::from_bytes::<HashMap<String, Value>>(&before_hand) else {
        return UseResult::Pass;
    };
    let Some(name) = tag_name(&stack) else {
        return UseResult::Pass;
    };
    let Some(before_ship) = api.actors.data(actor) else {
        return UseResult::Fail;
    };
    let Ok(mut ship) = serde_json::from_slice::<Ship>(&before_ship) else {
        return UseResult::Fail;
    };
    if !apply_name(&mut ship, &name) {
        return UseResult::Pass;
    }
    let Ok(after_ship) = serde_json::to_vec(&ship) else {
        return UseResult::Fail;
    };
    let saved = if ctx.creative {
        api.actors.set_data(actor, &after_ship)
    } else {
        let after_hand = if ctx.stack.count() == 1 {
            Vec::new()
        } else {
            let Ok(count) = i32::try_from(ctx.stack.count() - 1) else {
                return UseResult::Fail;
            };
            stack.insert("count".into(), Value::Int(count));
            let Ok(bytes) = fastnbt::to_bytes(&stack) else {
                return UseResult::Fail;
            };
            bytes
        };
        crate::compare_actor_hand(ctx, &before_hand, &after_hand, &before_ship, &after_ship)
    };
    if !saved {
        return UseResult::Fail;
    }
    if actor.set_custom_name(&name) != Some(true) {
        moddedmc_api::warn("Small Ships: could not publish saved ship name");
    }
    UseResult::Success
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unnamed_hulls_publish_release_defaults_and_keep_saved_names() {
        for (kind, expected) in [
            "Cog", "Brigg", "Galley", "Dhow", "Drakkar", "Caravel", "Galleon",
        ]
        .into_iter()
        .enumerate()
        {
            let mut ship = Ship::new(0, kind, 0.).unwrap();
            assert_eq!(
                published_name(&ship),
                Some(serde_json::json!({"text": expected}).to_string())
            );
            let custom = r#"{"text":"Dawn","bold":true}"#.to_string();
            ship.custom_name = Some(custom.clone());
            let restored: Ship =
                serde_json::from_slice(&serde_json::to_vec(&ship).unwrap()).unwrap();
            assert_eq!(published_name(&restored), Some(custom));
        }
    }

    #[test]
    fn named_tags_can_rename_valid_wrecks() {
        use crate::damage::Wreck;

        let mut ship = Ship::new(0, 0, 0.).unwrap();
        assert!(apply_name(&mut ship, r#"{"text":"Dawn"}"#));
        ship.hull_damage = Some(ship.health + 1.);
        ship.health = -1.;
        ship.wreck = Wreck::Sinking {
            animation: 0,
            ticks: 0,
        };
        assert!(apply_name(&mut ship, r#"{"text":"Dusk"}"#));
        ship.wreck = Wreck::Sunken { animation: 0 };
        let name = r#"{"text":"Midnight"}"#;
        assert!(apply_name(&mut ship, name));
        assert_eq!(published_name(&ship).as_deref(), Some(name));
        ship.wreck = Wreck::Sunken { animation: 4 };
        assert!(!apply_name(&mut ship, r#"{"text":"Invalid"}"#));
        assert_eq!(published_name(&ship).as_deref(), Some(name));
    }

    #[test]
    fn only_named_tags_rename_and_persist_styled_names() {
        let mut stack = HashMap::from([("id".into(), Value::String("minecraft:name_tag".into()))]);
        assert!(tag_name(&stack).is_none());
        stack.insert(
            "components".into(),
            Value::Compound(HashMap::from([(
                "minecraft:custom_name".into(),
                Value::Compound(HashMap::from([
                    ("text".into(), Value::String("Dawn".into())),
                    ("bold".into(), Value::Byte(1)),
                ])),
            )])),
        );
        let name = tag_name(&stack).unwrap();
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&name).unwrap(),
            serde_json::json!({"text": "Dawn", "bold": true})
        );
        let mut ship = Ship::new(0, 0, 0.).unwrap();
        assert!(ship.custom_name.is_none());
        ship.custom_name = Some(name);
        let restored: Ship = serde_json::from_slice(&serde_json::to_vec(&ship).unwrap()).unwrap();
        assert_eq!(restored.custom_name, ship.custom_name);
        stack.insert("id".into(), Value::String("minecraft:paper".into()));
        assert!(tag_name(&stack).is_none());
    }
}
