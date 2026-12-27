//! Effective first status-effect action from a native consumable stack.
use fastnbt::Value;
use moddedmc_api::stacks::PotionEffect;
use std::collections::HashMap;

/// Release Alchemy uses Entity activity for fire/sprint, but only a real
/// player's active destruction state can satisfy its Mining condition.
pub struct LivingActivity {
    pub burning: bool,
    pub sprinting: bool,
    pub mining: bool,
}

pub fn living_activity(entity: moddedmc_api::entities::Entity<'_>) -> LivingActivity {
    use moddedmc_api::abi::{ENTITY_NONPLAYER_BURNING, ENTITY_NONPLAYER_SPRINTING};

    if let Some(player) = entity.player_activity() {
        LivingActivity {
            burning: player.burning,
            sprinting: player.sprinting,
            mining: player.mining,
        }
    } else {
        let flags = entity.flags();
        LivingActivity {
            burning: flags & ENTITY_NONPLAYER_BURNING != 0,
            sprinting: flags & ENTITY_NONPLAYER_SPRINTING != 0,
            mining: false,
        }
    }
}

pub enum ConsumeEffect {
    Apply(Vec<PotionEffect>),
    Remove(Vec<String>),
    RemoveTag(String),
    Clear,
    WorldAction,
}

/// Resolve the actual current registry holders, not just effects that happen
/// to be on one player. None includes Hosts without mob-effect tag enumeration.
pub fn removal_tag_values(tag: &str) -> Option<Vec<String>> {
    moddedmc_api::tags::require()
        .ok()?
        .values("mob_effect", tag)
}

/// Both portable and placed Alchemy use exactly the same remove-effects
/// selector. A valid empty tag or empty list is not a reason to consume food.
pub fn removal_applies(
    rule: &ConsumeEffect,
    entity: moddedmc_api::entities::Entity<'_>,
    all: bool,
) -> Option<bool> {
    let host = moddedmc_api::effects::require().ok()?;
    let active = host.active_effects(entity)?;
    let matches = |ids: &[String]| {
        let has = |id: &String| active.iter().any(|(_, held)| held == id);
        !ids.is_empty()
            && if all {
                ids.iter().all(has)
            } else {
                ids.iter().any(has)
            }
    };
    match rule {
        ConsumeEffect::Remove(ids) => Some(matches(ids)),
        ConsumeEffect::RemoveTag(tag) => {
            if let Some(values) = removal_tag_values(tag) {
                Some(matches(&values))
            } else if !all {
                // On older Hosts membership can still prove "any" exactly.
                Some(
                    active
                        .iter()
                        .any(|(_, id)| host.status_effect_in_tag(entity, id, tag) == Some(true)),
                )
            } else {
                None
            }
        }
        _ => None,
    }
}

fn filter_resource_id(raw: &[u8]) -> Option<String> {
    let root: HashMap<String, Value> = fastnbt::from_bytes(raw).ok()?;
    let Value::String(id) = root.get("id")? else {
        return None;
    };
    (!id.is_empty()
        && id != "minecraft:air"
        && matches!(root.get("count"), Some(Value::Int(n)) if *n > 0))
    .then(|| id.clone())
}

/// The released Alchemy filter rejects an already present ItemResource,
/// including its own current slot. Counts are not part of that resource.
/// Compare the logical item ID separately from the native effective
/// components (including damage); never guess equality on a failed decode.
pub fn alchemy_resource_absent<'a>(
    sample: &[u8],
    existing: impl IntoIterator<Item = &'a [u8]>,
    mut identical_components: impl FnMut(&[u8], &[u8]) -> Option<bool>,
) -> bool {
    let Some(id) = filter_resource_id(sample) else {
        return false;
    };
    existing.into_iter().all(|other| {
        filter_resource_id(other).is_some_and(|other_id| {
            other_id != id || identical_components(other, sample) == Some(false)
        })
    })
}

/// The component comes from the host's effective stack inspection, including
/// vanilla defaults and explicit item overrides, not handwritten item IDs.
pub fn first_effect(bytes: &[u8], admit_world_action: bool) -> Option<ConsumeEffect> {
    let root: HashMap<String, Value> = fastnbt::from_bytes(bytes).ok()?;
    let Value::Compound(value) = root.get("value")? else {
        return None;
    };
    let Value::List(actions) = value.get("on_consume_effects")? else {
        return None;
    };
    for action in actions {
        let Value::Compound(action) = action else {
            continue;
        };
        let Some(Value::String(kind)) = action.get("type") else {
            continue;
        };
        match kind.trim_start_matches("minecraft:") {
            "apply_effects" => {
                let Value::List(entries) = action.get("effects")? else {
                    return None;
                };
                return Some(ConsumeEffect::Apply(
                    entries.iter().filter_map(potion).collect(),
                ));
            }
            "remove_effects" => return remove(action.get("effects")?),
            "clear_all_effects" => return Some(ConsumeEffect::Clear),
            "teleport_randomly" if admit_world_action => return Some(ConsumeEffect::WorldAction),
            _ => {}
        }
    }
    None
}

fn potion(entry: &Value) -> Option<PotionEffect> {
    let Value::Compound(effect) = entry else {
        return None;
    };
    let Value::String(id) = effect.get("id")? else {
        return None;
    };
    let amplifier = match effect.get("amplifier") {
        Some(Value::Int(value)) => u8::try_from(*value).ok()?,
        Some(Value::Byte(value)) => *value as u8,
        _ => 0,
    };
    Some(PotionEffect {
        id: id.clone(),
        amplifier,
        duration: 0,
    })
}

fn remove(raw: &Value) -> Option<ConsumeEffect> {
    Some(match raw {
        Value::String(id) => id.strip_prefix('#').map_or_else(
            || ConsumeEffect::Remove(vec![id.clone()]),
            |tag| ConsumeEffect::RemoveTag(tag.to_owned()),
        ),
        Value::List(entries) => ConsumeEffect::Remove(
            entries
                .iter()
                .filter_map(|id| match id {
                    Value::String(id) => Some(id.clone()),
                    _ => None,
                })
                .collect(),
        ),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn component(actions: Vec<Value>) -> Result<Vec<u8>, fastnbt::error::Error> {
        let value = Value::Compound(HashMap::from([(
            "on_consume_effects".into(),
            Value::List(actions),
        )]));
        fastnbt::to_bytes(&HashMap::from([("value", value)]))
    }

    fn action(kind: &str, selector: Option<Value>) -> Value {
        let mut values = HashMap::from([("type".into(), Value::String(kind.into()))]);
        if let Some(selector) = selector {
            values.insert("effects".into(), selector);
        }
        Value::Compound(values)
    }

    #[test]
    fn portable_admission_does_not_change_the_placed_first_status_action()
    -> Result<(), fastnbt::error::Error> {
        let bytes = component(vec![
            action("minecraft:teleport_randomly", None),
            action("minecraft:clear_all_effects", None),
            action(
                "remove_effects",
                Some(Value::String("minecraft:poison".into())),
            ),
        ])?;
        assert!(matches!(
            first_effect(&bytes, true),
            Some(ConsumeEffect::WorldAction)
        ));
        assert!(matches!(
            first_effect(&bytes, false),
            Some(ConsumeEffect::Clear)
        ));
        Ok(())
    }

    #[test]
    fn exposes_direct_effects_and_tags_as_different_selectors() -> Result<(), fastnbt::error::Error>
    {
        let direct = component(vec![action(
            "remove_effects",
            Some(Value::List(vec![
                Value::String("minecraft:poison".into()),
                Value::String("minecraft:wither".into()),
            ])),
        )])?;
        let tag = component(vec![action(
            "remove_effects",
            Some(Value::String("#test:cures".into())),
        )])?;
        assert!(matches!(
            first_effect(&direct, false),
            Some(ConsumeEffect::Remove(ids)) if ids == ["minecraft:poison", "minecraft:wither"]
        ));
        assert!(matches!(
            first_effect(&tag, false),
            Some(ConsumeEffect::RemoveTag(id)) if id == "test:cures"
        ));
        assert!(first_effect(b"bad NBT", false).is_none());
        Ok(())
    }

    #[test]
    fn alchemy_ghost_resources_ignore_count_but_not_id_or_effective_components()
    -> Result<(), fastnbt::error::Error> {
        let item = |id: &str, count: i32, mark: i32| {
            fastnbt::to_bytes(&HashMap::from([
                ("id", Value::String(id.into())),
                ("count", Value::Int(count)),
                ("components", Value::Compound(HashMap::from([(
                    "minecraft:custom_data".into(),
                    Value::Compound(HashMap::from([("Lot".into(), Value::Int(mark))])),
                )]))),
            ]))
        };
        let sample = item("minecraft:honey_bottle", 1, 1)?;
        let same = item("minecraft:honey_bottle", 3, 1)?;
        let distinct = item("minecraft:honey_bottle", 1, 2)?;
        let other = item("minecraft:milk_bucket", 1, 1)?;
        let compare = |a: &[u8], b: &[u8]| {
            let a: HashMap<String, Value> = fastnbt::from_bytes(a).ok()?;
            let b: HashMap<String, Value> = fastnbt::from_bytes(b).ok()?;
            Some(a.get("components") == b.get("components"))
        };
        assert!(!alchemy_resource_absent(
            &sample,
            [same.as_slice()],
            compare
        ));
        assert!(alchemy_resource_absent(
            &sample,
            [distinct.as_slice()],
            compare
        ));
        assert!(!alchemy_resource_absent(
            &sample,
            [distinct.as_slice(), same.as_slice()],
            compare
        ));
        assert!(alchemy_resource_absent(
            &sample,
            [other.as_slice()],
            |_, _| None
        ));
        assert!(!alchemy_resource_absent(
            &sample,
            [same.as_slice()],
            |_, _| None
        ));
        assert!(!alchemy_resource_absent(
            &sample,
            [b"bad NBT".as_slice()],
            compare
        ));
        assert!(!alchemy_resource_absent(b"bad NBT", [], compare));
        Ok(())
    }
}
