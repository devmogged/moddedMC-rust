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
