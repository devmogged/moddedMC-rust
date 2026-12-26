//! Recruits 1.15.2 temporarily puts food and drink in the offhand.
//! All recoverable inventory stays in the recruit record; the carrier only
//! runs the animation and its normal finish (including native item effects).

use fastnbt::Value;
use moddedmc_api::{entities::Entity, equipment::Slot, stacks};

use crate::{
    MOBS, ai,
    model::{self, Recruit},
};

use super::{EQUIPMENT, held_stack, is_shield, shields};

#[derive(Clone, Copy, Eq, PartialEq)]
pub(crate) enum Use {
    Potion,
    Meal,
}

pub(super) fn active(mob: Entity<'_>) -> Option<Use> {
    shields().get(&mob.id()).and_then(|shield| shield.consuming)
}

pub(super) fn using_offhand(mob: Entity<'_>) -> bool {
    EQUIPMENT
        .get()
        .and_then(|equipment| equipment.living_use_state(mob))
        .is_some_and(|usage| usage.main_hand == Some(false))
}

/// Preserve the old reserve policy for special offhands and for food whose
/// components change its planned remainder or request an unsupported use.
pub(crate) fn native_meal(state: &Recruit, stack: &[u8]) -> bool {
    native_meal_with(state, stack, |requested| {
        let Some(actual) = stacks::require()
            .ok()
            .and_then(|stacks| stacks.component(stack, "minecraft:consumable"))
        else {
            return false;
        };
        requested.is_none_or(|value| same_consumption_actions(value, &actual))
    })
}

/// The host has already decoded the stack. Only borrow the hand for a normal eat/drink
/// whose listed consequences are native status changes or registered sounds, never movement or an unknown action.
fn bounded_native_use(component: &Value) -> bool {
    let Value::Compound(use_data) = component else {
        return false;
    };
    let (Some(Value::Float(seconds)), Some(Value::String(animation)), Some(Value::List(effects))) = (
        use_data.get("consume_seconds"),
        use_data.get("animation"),
        use_data.get("on_consume_effects"),
    ) else {
        return false;
    };
    // A native use must produce at least one whole tick of signed duration.
    let ticks = f64::from(*seconds) * 20.0;
    if !(1.0..=f64::from(i32::MAX)).contains(&ticks)
        || !matches!(animation.as_str(), "eat" | "drink")
        || effects.is_empty()
    {
        return false;
    }
    effects.iter().all(|effect| {
        let Value::Compound(fields) = effect else {
            return false;
        };
        let Some(Value::String(kind)) = fields.get("type") else {
            return false;
        };
        match kind.strip_prefix("minecraft:").unwrap_or(kind) {
            "apply_effects" | "remove_effects" | "clear_all_effects" => true,
            // The host plays only the registered-ID form, never an inline sound
            // definition. Do not treat a missing sound as a usable completion.
            "play_sound" => matches!(fields.get("sound"), Some(Value::String(id))
                if id.strip_prefix("minecraft:").is_some_and(|path| !path.is_empty()
                    && path.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit()
                        || matches!(c, b'_' | b'-' | b'.' | b'/')))),
            _ => false,
        }
    })
}

// Independently encoded reserve stacks can lose an action or a nested status during
// native decoding. Only borrow the hand when the host retained the consequences.
fn same_consumption_actions(requested: &Value, normalized: &[u8]) -> bool {
    fn effects(value: &Value) -> Option<&[Value]> {
        let Value::Compound(fields) = value else {
            return None;
        };
        let Value::List(list) = fields.get("on_consume_effects")? else {
            return None;
        };
        Some(list)
    }
    fn matches_action(a: &Value, b: &Value) -> bool {
        let (Value::Compound(a), Value::Compound(b)) = (a, b) else {
            return false;
        };
        let (Some(Value::String(left)), Some(Value::String(right))) =
            (a.get("type"), b.get("type"))
        else {
            return false;
        };
        let kind = left.strip_prefix("minecraft:").unwrap_or(left);
        if kind != right.strip_prefix("minecraft:").unwrap_or(right) {
            return false;
        }
        match kind {
            "play_sound" => a.get("sound").is_some() && a.get("sound") == b.get("sound"),
            "apply_effects" => {
                matches!(a.get("effects"), Some(Value::List(v)) if !v.is_empty())
                    && matches!(a.get("probability"), Some(Value::Float(p)) if (0.0..=1.0).contains(p))
                    && a.get("probability") == b.get("probability")
                    && a.get("effects") == b.get("effects")
            }
            "remove_effects" => a.get("effects").is_some() && a.get("effects") == b.get("effects"),
            "clear_all_effects" => true,
            _ => false,
        }
    }
    let Some(before) = effects(requested) else {
        return false;
    };
    let Ok(Value::Compound(wrapper)) = fastnbt::from_bytes::<Value>(normalized) else {
        return false;
    };
    let Some(after) = wrapper.get("value").and_then(effects) else {
        return false;
    };
    !before.is_empty()
        && before.len() == after.len()
        && before.iter().zip(after).all(|(a, b)| matches_action(a, b))
}

/// The complete remainder is already reserved durably by `prepare_reserved_meal`.
/// Only borrow the live hand when restart recovery also recognizes the resulting
/// container. A different item or a count-changing template stays on the old path.
fn recoverable_container(template: &Value) -> bool {
    let Value::Compound(item) = template else {
        return false;
    };
    matches!(item.get("id"), Some(Value::String(id)) if matches!(id.as_str(), "minecraft:bowl" | "minecraft:glass_bottle"))
        && item
            .keys()
            .all(|key| matches!(key.as_str(), "id" | "count" | "components"))
        && matches!(
            item.get("count"),
            None | Some(Value::Int(1)) | Some(Value::Byte(1))
        )
        && match item.get("components") {
            None => true,
            Some(Value::Compound(patch)) => patch.keys().all(|key| {
                matches!(
                    key.as_str(),
                    "minecraft:custom_data"
                        | "minecraft:custom_name"
                        | "minecraft:item_name"
                        | "minecraft:lore"
                )
            }),
            _ => false,
        }
}

fn native_meal_with(
    state: &Recruit,
    stack: &[u8],
    has_native_use: impl Fn(Option<&Value>) -> bool,
) -> bool {
    if state.equipment[1]
        .as_deref()
        .is_some_and(|item| !is_shield(item))
    {
        return false;
    }
    let Ok(Value::Compound(data)) = fastnbt::from_bytes::<Value>(stack) else {
        return false;
    };
    let Some(Value::String(item)) = data.get("id") else {
        return false;
    };
    item.starts_with("minecraft:")
        && match data.get("components") {
            None => true,
            Some(Value::Compound(patch)) => {
                patch
                    .iter()
                    .all(|(component, value)| match component.as_str() {
                        "minecraft:custom_data"
                        | "minecraft:custom_name"
                        | "minecraft:item_name"
                        | "minecraft:lore" => true,
                        // Nutrition changes neither the use action nor its remainder. An item
                        // made edible by FOOD alone need not have a native use to finish.
                        "minecraft:food" => has_native_use(None),
                        "minecraft:consumable" => {
                            bounded_native_use(value) && has_native_use(Some(value))
                        }
                        "minecraft:use_remainder" => {
                            recoverable_container(value) && has_native_use(None)
                        }
                        // This is the vanilla recipe's effect payload, not an
                        // override of its use duration or single bowl remainder.
                        "minecraft:suspicious_stew_effects" => item == "minecraft:suspicious_stew",
                        _ => false,
                    })
            }
            _ => false,
        }
}

/// The caller has already selected exactly one item and planned its remainder.
/// A failed hand change or start does not withdraw it from the reserve.
pub(crate) fn begin(mob: Entity<'_>, next: &Recruit, item: &[u8], kind: Use) -> bool {
    let (Some(equipment), Some(mobs)) = (EQUIPMENT.get(), MOBS.get()) else {
        return false;
    };
    let durable = next.equipment[1].as_deref();
    // Let the shield goal publish any pending native wear before borrowing it.
    if !crate::inventory::same_stack(held_stack(mob, false).as_deref(), durable)
        || !equipment.set_living_equipment(mob, Slot::OffHand, Some(item), true)
    {
        return false;
    }
    if !equipment.start_living_use(mob, false, 0) || !mobs.set_state(mob, &next.encode()) {
        equipment.set_living_equipment(mob, Slot::OffHand, durable, true);
        return false;
    }
    let mut map = shields();
    let shield = map.entry(mob.id()).or_default();
    shield.consuming = Some(kind);
    shield.saved = None; // Death must drop the saved shield, not the borrowed stack.
    shield.raised = false;
    true
}

fn restore(mob: Entity<'_>, state: &Recruit) -> bool {
    EQUIPMENT.get().is_some_and(|equipment| {
        equipment.set_living_equipment(mob, Slot::OffHand, state.equipment[1].as_deref(), true)
    })
}

pub(crate) fn recover(mob: Entity<'_>, state: &Recruit) {
    // A save may contain the temporary item or its native remainder. Its
    // inventory charge is already durable: never reapply effects or refund.
    if active(mob).is_none()
        && let Some(held) = held_stack(mob, false)
        && (matches!(
            model::item_id(&held).as_deref(),
            Some("minecraft:potion" | "minecraft:glass_bottle" | "minecraft:bowl")
        ) || stacks::require_inspection()
            .is_ok_and(|inspection| inspection.food(&held).is_some()))
    {
        restore(mob, state);
    }
}

pub(super) fn finish(mob: Entity<'_>, state: &Recruit, kind: Use) {
    if active(mob) != Some(kind) || !restore(mob, state) {
        return;
    }
    if kind == Use::Meal {
        // RecruitEatGoal.stop, not start, awards 2.5 morale.
        let mut next = state.clone();
        next.adjust_morale(10);
        if !MOBS
            .get()
            .is_some_and(|mobs| mobs.set_state(mob, &next.encode()))
        {
            return;
        }
        ai::apply_morale_effects(mob, &next);
    }
    if let Some(shield) = shields().get_mut(&mob.id()) {
        shield.consuming = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    #[test]
    fn changed_nutrition_requires_an_unmodified_native_use() {
        let state = Recruit::new(model::Class::Shieldman, [0.; 3]);
        let food = Value::Compound(HashMap::from([
            ("nutrition".into(), Value::Int(7)),
            ("saturation".into(), Value::Float(1.5)),
        ]));
        let make = |id: &str, other: Option<&str>| {
            let mut patch = HashMap::from([("minecraft:food".to_owned(), food.clone())]);
            if let Some(key) = other {
                patch.insert(key.to_owned(), Value::Compound(HashMap::new()));
            }
            fastnbt::to_bytes(&HashMap::from([
                ("id", Value::String(id.into())),
                ("count", Value::Int(1)),
                ("components", Value::Compound(patch)),
            ]))
            .unwrap()
        };
        assert!(native_meal_with(
            &state,
            &make("minecraft:honey_bottle", None),
            |_| true
        ));
        assert!(!native_meal_with(
            &state,
            &make("minecraft:stick", None),
            |_| false
        ));
        for key in [
            "minecraft:consumable",
            "!minecraft:consumable",
            "minecraft:use_remainder",
        ] {
            assert!(!native_meal_with(
                &state,
                &make("minecraft:honey_bottle", Some(key)),
                |_| true
            ));
        }
    }

    #[test]
    fn accepts_native_status_actions_but_not_compound_movement_or_invalid_durations() {
        let usage = |seconds: f32, animation: &str, kinds: &[&str]| {
            Value::Compound(HashMap::from([
                ("consume_seconds".into(), Value::Float(seconds)),
                ("animation".into(), Value::String(animation.into())),
                (
                    "on_consume_effects".into(),
                    Value::List(
                        kinds
                            .iter()
                            .map(|kind| {
                                Value::Compound(HashMap::from([(
                                    "type".into(),
                                    Value::String((*kind).into()),
                                )]))
                            })
                            .collect(),
                    ),
                ),
            ]))
        };
        for kind in [
            "apply_effects",
            "minecraft:remove_effects",
            "clear_all_effects",
        ] {
            assert!(bounded_native_use(&usage(1.6, "drink", &[kind])));
        }
        for kinds in [
            &[][..],
            &["play_sound"][..],
            &["clear_all_effects", "teleport_randomly"][..],
            &["another:apply_effects"][..],
        ] {
            assert!(!bounded_native_use(&usage(1.6, "eat", kinds)));
        }
        for duration in [0.0, 0.01, f32::NAN, f32::INFINITY] {
            assert!(!bounded_native_use(&usage(
                duration,
                "eat",
                &["clear_all_effects"]
            )));
        }
        assert!(!bounded_native_use(&usage(
            1.6,
            "block",
            &["clear_all_effects"]
        )));
    }

    #[test]
    fn accepts_typed_stock_sound_and_keeps_nonlocal_effects_on_the_old_path() {
        let sound = |value| {
            Value::Compound(HashMap::from([
                ("type".into(), Value::String("minecraft:play_sound".into())),
                ("sound".into(), value),
            ]))
        };
        let event = sound(Value::String("minecraft:block.snow.break".into()));
        let usage = |effects| {
            Value::Compound(HashMap::from([
                ("consume_seconds".into(), Value::Float(1.6)),
                ("animation".into(), Value::String("drink".into())),
                ("on_consume_effects".into(), Value::List(effects)),
            ]))
        };
        assert!(bounded_native_use(&usage(vec![event.clone()])));
        let clear = Value::Compound(HashMap::from([(
            "type".into(),
            Value::String("clear_all_effects".into()),
        )]));
        assert!(bounded_native_use(&usage(vec![clear, event.clone()])));
        let movement = Value::Compound(HashMap::from([(
            "type".into(),
            Value::String("teleport_randomly".into()),
        )]));
        assert!(!bounded_native_use(&usage(vec![event, movement])));
        for invalid in [
            Value::String("example:custom".into()),
            Value::String("minecraft:".into()),
            Value::Compound(HashMap::from([(
                "sound_id".into(),
                Value::String("minecraft:block.snow.break".into()),
            )])),
        ] {
            assert!(!bounded_native_use(&usage(vec![sound(invalid)])));
        }
    }

    #[test]
    fn independently_restored_unknown_sound_cannot_become_a_generic_eat_cue() {
        let use_sound = |id: &str| {
            Value::Compound(HashMap::from([(
                "on_consume_effects".into(),
                Value::List(vec![Value::Compound(HashMap::from([
                    ("type".into(), Value::String("play_sound".into())),
                    ("sound".into(), Value::String(id.into())),
                ]))]),
            )]))
        };
        let requested = use_sound("minecraft:block.snow.break");
        let effective = |value| {
            fastnbt::to_bytes(&Value::Compound(HashMap::from([("value".into(), value)]))).unwrap()
        };
        assert!(same_consumption_actions(
            &requested,
            &effective(requested.clone())
        ));
        assert!(!same_consumption_actions(
            &use_sound("minecraft:no_such_sound"),
            &effective(use_sound("minecraft:entity.generic.eat"))
        ));
        assert!(!same_consumption_actions(
            &requested,
            &effective(use_sound("minecraft:entity.generic.eat"))
        ));
        assert!(!same_consumption_actions(&requested, &[]));
    }

    #[test]
    fn requires_the_same_ordered_status_actions_and_each_nested_effect() {
        fn make(kind: &str, fields: Vec<(&str, Value)>) -> Value {
            let mut fields: HashMap<String, Value> =
                fields.into_iter().map(|(k, v)| (k.to_owned(), v)).collect();
            fields.insert("type".into(), Value::String(kind.into()));
            Value::Compound(fields)
        }
        fn use_data(actions: Vec<Value>) -> Value {
            Value::Compound(HashMap::from([(
                "on_consume_effects".into(),
                Value::List(actions),
            )]))
        }
        fn normalized(actions: Vec<Value>) -> Vec<u8> {
            fastnbt::to_bytes(&HashMap::from([("value", use_data(actions))])).unwrap()
        }
        let status = |id: &str| {
            Value::Compound(HashMap::from([
                ("id".into(), Value::String(id.into())),
                ("duration".into(), Value::Int(50)),
            ]))
        };
        let apply = |v: Vec<Value>, p: f32| {
            make(
                "apply_effects",
                vec![
                    ("effects", Value::List(v)),
                    ("probability", Value::Float(p)),
                ],
            )
        };
        let haste = status("minecraft:haste");
        let speed = status("minecraft:speed");
        let both = apply(vec![haste.clone(), speed.clone()], 1.0);
        let clear = make("clear_all_effects", vec![]);
        let requested = use_data(vec![both.clone(), clear.clone()]);
        assert!(same_consumption_actions(
            &requested,
            &normalized(vec![both.clone(), clear.clone()])
        ));
        for changed in [
            vec![clear.clone()],
            vec![clear.clone(), both],
            vec![apply(vec![haste.clone()], 1.0), clear.clone()],
            vec![
                apply(vec![haste.clone(), speed.clone()], 0.5),
                clear.clone(),
            ],
            vec![apply(vec![speed, haste], 1.0), clear.clone()],
        ] {
            assert!(!same_consumption_actions(&requested, &normalized(changed)));
        }
        let empty = apply(vec![], 1.0);
        assert!(!same_consumption_actions(
            &use_data(vec![empty.clone()]),
            &normalized(vec![empty])
        ));
    }

    #[test]
    fn only_a_single_recoverable_bowl_or_bottle_can_replace_the_use_remainder() {
        let template = |id: &str, count: i32, component: &str| {
            Value::Compound(HashMap::from([
                ("id".into(), Value::String(id.into())),
                ("count".into(), Value::Int(count)),
                (
                    "components".into(),
                    Value::Compound(HashMap::from([(
                        component.into(),
                        Value::Compound(HashMap::new()),
                    )])),
                ),
            ]))
        };
        for id in ["minecraft:bowl", "minecraft:glass_bottle"] {
            assert!(recoverable_container(&template(
                id,
                1,
                "minecraft:custom_data"
            )));
            assert!(!recoverable_container(&template(
                id,
                2,
                "minecraft:custom_data"
            )));
            assert!(!recoverable_container(&template(
                id,
                1,
                "minecraft:consumable"
            )));
        }
        assert!(!recoverable_container(&template(
            "minecraft:diamond",
            1,
            "minecraft:custom_data"
        )));
    }

    #[test]
    fn only_stew_admits_its_native_effect_payload_without_overriding_use() {
        let state = Recruit::new(model::Class::Shieldman, [0.; 3]);
        let candidate = |item: &str, component: &str| {
            let mut data = HashMap::from([
                ("id", Value::String(item.to_owned())),
                ("count", Value::Int(1)),
            ]);
            data.insert(
                "components",
                Value::Compound(HashMap::from([(component.to_owned(), Value::List(vec![]))])),
            );
            fastnbt::to_bytes(&data).unwrap()
        };
        let stew = "minecraft:suspicious_stew";
        let effects = "minecraft:suspicious_stew_effects";
        assert!(native_meal(&state, &candidate(stew, effects)));
        assert!(!native_meal(&state, &candidate("minecraft:apple", effects)));
        for key in ["minecraft:consumable", "minecraft:use_remainder"] {
            assert!(!native_meal(&state, &candidate(stew, key)));
        }
    }
}
