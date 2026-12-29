//! Effective first status-effect action from a native consumable stack.
use fastnbt::Value;
use moddedmc_api::stacks::PotionEffect;
use std::collections::HashMap;

/// A placed Feeding Upgrade queries the players whose current bounding boxes
/// intersect the one-block AABB inflated by the released range of three.
/// An edge touching without positive overlap is not a target.
pub fn placed_feeding_in_range(body: moddedmc_api::abi::EntityBody, block: [i32; 3]) -> bool {
    (0..3).all(|axis| {
        let b = f64::from(block[axis]);
        body.max[axis] > b - 3.0 && body.min[axis] < b + 4.0
    })
}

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

    #[test]
    fn placed_feeding_uses_strict_body_intersection_not_feet_or_center() {
        let block = [4, 150, 4];
        let body = |min, max| moddedmc_api::abi::EntityBody {
            min,
            max,
            input: [0.0; 3],
        };
        assert!(placed_feeding_in_range(
            body([7.825, 150.0, 4.2], [8.425, 151.8, 4.8]),
            block,
        ));
        assert!(!placed_feeding_in_range(
            body([8.2, 150.0, 4.2], [8.8, 151.8, 4.8]),
            block,
        ));
        assert!(!placed_feeding_in_range(
            body([6.2, 154.0, 4.2], [6.8, 155.8, 4.8]),
            block,
        ));
        assert!(!placed_feeding_in_range(
            body([0.4, 150.0, 4.2], [1.0, 151.8, 4.8]),
            block,
        ));
        assert!(placed_feeding_in_range(
            body([4.2, 146.5, 4.2], [4.8, 148.3, 4.8]),
            block,
        ));
    }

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
}
