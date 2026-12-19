//! Native 26.3 saved-stack templates for the Create-family ProcessingOutput codec.
//! Chance, counts, fluid results, recipe admission and host registry validation remain with the port.
use fastnbt::Value as Nbt;
use serde_json::Value as Json;
use std::collections::HashMap;

pub type ItemTemplate = HashMap<String, Nbt>;

fn identifier(raw: &str) -> Option<String> {
    let (ns, path) = raw.split_once(':').unwrap_or(("minecraft", raw));
    let allowed = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit() || b"_.-".contains(&b);
    if ns.is_empty()
        || path.is_empty()
        || !ns.bytes().all(allowed)
        || !path.bytes().all(|b| allowed(b) || b == b'/')
    {
        return None;
    }
    Some(format!("{ns}:{path}"))
}

/// Convert JSON data, not a textual SNBT literal. Never truncate an integer into a float.
pub fn json_to_nbt(value: &Json) -> Option<Nbt> {
    Some(match value {
        Json::Null => return None,
        Json::Bool(value) => Nbt::Byte(i8::from(*value)),
        Json::Number(value) if value.is_f64() => Nbt::Double(value.as_f64()?),
        Json::Number(value) => {
            let n = value.as_i64()?;
            i32::try_from(n).map_or(Nbt::Long(n), Nbt::Int)
        }
        Json::String(value) => Nbt::String(value.clone()),
        Json::Array(values) => Nbt::List(values.iter().map(json_to_nbt).collect::<Option<_>>()?),
        Json::Object(values) => Nbt::Compound(
            values
                .iter()
                .map(|(k, v)| Some((k.clone(), json_to_nbt(v)?)))
                .collect::<Option<_>>()?,
        ),
    })
}

/// Keep complete result data. The host must still validate the result against its item and component registries.
pub fn item_template(id: &str, patch: Option<&Json>) -> Option<ItemTemplate> {
    let id = identifier(id)?;
    if id == "minecraft:air" {
        return None;
    }
    let mut stack = HashMap::from([("id".into(), Nbt::String(id))]);
    if let Some(patch) = patch {
        stack.insert("components".into(), Nbt::Compound(component_patch(patch)?));
    }
    Some(stack)
}

fn component_patch(patch: &Json) -> Option<HashMap<String, Nbt>> {
    // 1.21.1 can encode 0..255, but the stock 26.3 ItemEnchantments codec only
    // accepts 1..255. Reject a zero-bearing recipe rather than dropping that entry.
    let mut parts = HashMap::new();
    let mut hidden = Vec::new();
    for (raw, value) in patch.as_object()? {
        let remove = raw.starts_with('!');
        let id = identifier(raw.strip_prefix('!').unwrap_or(raw))?;
        let (key, opposite) = if remove {
            (format!("!{id}"), id.clone())
        } else {
            (id.clone(), format!("!{id}"))
        };
        if parts.contains_key(&key) || parts.contains_key(&opposite) {
            return None;
        }
        let data = if remove {
            if !value.as_object()?.is_empty() {
                return None;
            }
            Nbt::Compound(HashMap::new())
        } else if matches!(
            id.as_str(),
            "minecraft:enchantments" | "minecraft:stored_enchantments"
        ) {
            let obj = value.as_object()?;
            let levels = if let Some(levels) = obj.get("levels") {
                if obj.keys().any(|k| k != "levels" && k != "show_in_tooltip") {
                    return None;
                }
                if let Some(show) = obj.get("show_in_tooltip")
                    && !show.as_bool()?
                {
                    hidden.push(id.clone());
                }
                levels.as_object()?
            } else {
                obj
            };
            let mut out = HashMap::new();
            for (ench, level) in levels {
                let n = i32::try_from(level.as_i64()?).ok()?;
                if !(1..=255).contains(&n) || out.insert(identifier(ench)?, Nbt::Int(n)).is_some() {
                    return None;
                }
            }
            Nbt::Compound(out)
        } else {
            json_to_nbt(value)?
        };
        parts.insert(key, data);
    }
    if !hidden.is_empty() {
        if parts.contains_key("!minecraft:tooltip_display") {
            return None;
        }
        let tip = parts
            .entry("minecraft:tooltip_display".to_owned())
            .or_insert_with(|| Nbt::Compound(HashMap::new()));
        let Nbt::Compound(fields) = tip else {
            return None;
        };
        if fields
            .keys()
            .any(|k| k != "hide_tooltip" && k != "hidden_components")
            || fields
                .get("hide_tooltip")
                .is_some_and(|v| !matches!(v, Nbt::Byte(0 | 1)))
        {
            return None;
        }
        let Nbt::List(list) = fields
            .entry("hidden_components".to_owned())
            .or_insert_with(|| Nbt::List(Vec::new()))
        else {
            return None;
        };
        if !list
            .iter()
            .all(|v| matches!(v,Nbt::String(s) if identifier(s).as_deref()==Some(s.as_str())))
        {
            return None;
        }
        hidden.sort_unstable();
        for id in hidden {
            let value = Nbt::String(id);
            if !list.contains(&value) {
                list.push(value)
            }
        }
    }
    Some(parts)
}

/// Project one release component predicate onto its saved 26.3 value. A 1.21.1
/// enchantment also has a per-component visibility flag; other hidden components and
/// the whole-item tooltip switch must not affect a non-strict enchantment predicate.
pub fn predicate_component(key: &str, value: &Json) -> Option<(String, Nbt, Option<bool>)> {
    let key = identifier(key)?;
    let visibility = if matches!(
        key.as_str(),
        "minecraft:enchantments" | "minecraft:stored_enchantments"
    ) && value.get("levels").is_some()
    {
        Some(
            !value
                .get("show_in_tooltip")
                .map_or(Some(true), Json::as_bool)?,
        )
    } else {
        None
    };
    let raw = Json::Object(serde_json::Map::from_iter([(key.clone(), value.clone())]));
    let target = component_patch(&raw)?.remove(&key)?;
    Some((key, target, visibility))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn input_enchantments_project_their_own_visibility_but_flat_target_components_do_not() {
        let (key, saved, hidden) =
            predicate_component("enchantments", &json!({"levels":{"unbreaking":1}})).unwrap();
        assert_eq!(key, "minecraft:enchantments");
        assert_eq!(saved, fastnbt::nbt!({"minecraft:unbreaking":1i32}));
        assert_eq!(hidden, Some(false));
        let (_, _, hidden) = predicate_component(
            "stored_enchantments",
            &json!({"levels":{"mending":1},"show_in_tooltip":false}),
        )
        .unwrap();
        assert_eq!(hidden, Some(true));
        assert_eq!(
            predicate_component("minecraft:enchantments", &json!({"minecraft:unbreaking":1}),)
                .unwrap()
                .2,
            None
        );
    }

    #[test]
    fn missing_empty_removed_and_false_remain_distinct() {
        let raw = json!({"!minecraft:rarity":{}, "enchantment_glint_override":false,
            "custom_data":{"id":17, "n":3147483648_i64, "enabled":false, "ratio":0.25}});
        let none = item_template("quartz", None).unwrap();
        assert_eq!(
            none.get("id"),
            Some(&Nbt::String("minecraft:quartz".into()))
        );
        assert!(!none.contains_key("components"));
        assert_eq!(
            item_template("quartz", Some(&json!({}))).unwrap()["components"],
            fastnbt::nbt!({})
        );
        let actual = item_template("quartz", Some(&raw)).unwrap();
        assert_eq!(
            actual["components"],
            fastnbt::nbt!({
                "!minecraft:rarity":{}, "minecraft:enchantment_glint_override":0i8,
                "minecraft:custom_data":{"id":17i32,"n":3147483648_i64,"enabled":0i8,"ratio":0.25f64}
            })
        );
    }

    #[test]
    fn enchantments_preserve_legacy_visibility_and_other_components() {
        let raw = json!({"stored_enchantments":{"levels":{"channeling":1},"show_in_tooltip":false},
            "minecraft:enchantments":{"levels":{"minecraft:unbreaking":2},"show_in_tooltip":false},
            "minecraft:tooltip_display":{"hide_tooltip":true,"hidden_components":["minecraft:attribute_modifiers","minecraft:enchantments"]}});
        let patch = item_template("minecraft:enchanted_book", Some(&raw)).unwrap();
        assert_eq!(
            patch["components"],
            fastnbt::nbt!({
                "minecraft:stored_enchantments":{"minecraft:channeling":1i32},
                "minecraft:enchantments":{"minecraft:unbreaking":2i32},
                "minecraft:tooltip_display":{"hide_tooltip":1i8,"hidden_components":["minecraft:attribute_modifiers","minecraft:enchantments","minecraft:stored_enchantments"]}
            })
        );
        assert!(
            item_template("paper", Some(&json!({"enchantments":{"unbreaking":-1}})),).is_none()
        );
        assert!(item_template("paper", Some(&json!({"enchantments":{"unbreaking":0}}))).is_none());
        assert!(
            predicate_component(
                "stored_enchantments",
                &json!({"levels":{"mending":1,"efficiency":0}})
            )
            .is_none()
        );
        assert!(
            predicate_component("enchantments", &json!({"levels":{"unbreaking":255}})).is_some()
        );
    }

    #[test]
    fn malformed_or_conflicting_patches_refuse_the_entire_output() {
        for bad in [
            json!(null),
            json!([]),
            json!({"x":null}),
            json!({"!custom_data":{"bad":1}}),
            json!({"!custom_data":{},"minecraft:custom_data":{}}),
            json!({"minecraft:custom_data":{},"custom_data":{}}),
            json!({"enchantments":{"levels":{"unbreaking":256}}}),
            json!({"enchantments":{"levels":{"unbreaking":1,"minecraft:unbreaking":1}}}),
            json!({"enchantments":{"levels":{},"show_in_tooltip":0}}),
            json!({"enchantments":{"levels":{},"show_in_tooltip":false},"!tooltip_display":{}}),
            json!({"enchantments":{"levels":{},"show_in_tooltip":false},"tooltip_display":{"unknown":1}}),
        ] {
            assert!(item_template("paper", Some(&bad)).is_none(), "{bad}");
        }
        for bad in ["", "minecraft:", "bad id", "foo:bar:baz", "minecraft:air"] {
            assert!(item_template(bad, None).is_none());
        }
    }
}
