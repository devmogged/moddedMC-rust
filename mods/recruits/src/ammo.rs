//! Held ammunition selection and controlled-arrow hit effects.
use std::sync::OnceLock;

use moddedmc_api::{
    InterfaceUnavailable,
    entities::Entity,
    stacks::{self, ItemInspection},
};

use crate::model::{Class, Recruit, item_id, stack_count, with_stack_count};

static INSPECTION: OnceLock<ItemInspection> = OnceLock::new();

pub(crate) fn initialize() -> Result<(), InterfaceUnavailable> {
    let _ = INSPECTION.set(stacks::require_inspection()?);
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ArrowKind {
    Plain,
    Spectral,
    Tipped,
}

impl ArrowKind {
    fn from_id(id: &str) -> Option<Self> {
        match id {
            "minecraft:arrow" => Some(Self::Plain),
            "minecraft:spectral_arrow" => Some(Self::Spectral),
            "minecraft:tipped_arrow" => Some(Self::Tipped),
            _ => None,
        }
    }
}

pub(crate) fn accepts_special_arrow(class: Class, id: &str) -> bool {
    matches!(class, Class::Bowman | Class::Nomad)
        && matches!(
            ArrowKind::from_id(id),
            Some(ArrowKind::Spectral | ArrowKind::Tipped)
        )
}

pub(crate) fn can_reserve(class: Class, id: &str) -> bool {
    matches!(class, Class::Bowman | Class::Nomad | Class::Crossbowman)
        && ArrowKind::from_id(id).is_some()
}

fn reserve_slot(state: &Recruit) -> Option<usize> {
    state.spare_equipment.iter().position(|stack| {
        item_id(stack).is_some_and(|id| can_reserve(state.class, &id))
            && stack_count(stack).is_some()
    })
}

fn offhand_arrow(state: &Recruit) -> Option<(ArrowKind, &[u8])> {
    if !matches!(state.class, Class::Bowman | Class::Nomad) {
        return None;
    }
    let stack = state.equipment[1].as_deref()?;
    Some((ArrowKind::from_id(item_id(stack)?.as_str())?, stack))
}

/// Bows use their held projectile before inventory; crossbows in the pinned
/// release consume inventory ammunition but construct an ordinary arrow.
pub(crate) fn selected(state: &Recruit) -> (ArrowKind, Option<&[u8]>) {
    if let Some((kind, stack)) = offhand_arrow(state) {
        return (kind, Some(stack));
    }
    if matches!(state.class, Class::Bowman | Class::Nomad)
        && let Some(stack) = reserve_slot(state).and_then(|slot| state.spare_equipment.get(slot))
        && let Some(kind) = item_id(stack).as_deref().and_then(ArrowKind::from_id)
    {
        return (kind, Some(stack));
    }
    (ArrowKind::Plain, None)
}

/// BowmanEntity.java:168-169,225-226 reads Flame from the selected arrow.
pub(crate) fn flame(state: &Recruit) -> bool {
    selected(state)
        .1
        .is_some_and(|stack| crate::ranged::enchantment_level(stack, "minecraft:flame") > 0)
}

pub(crate) fn available(state: &Recruit, required: bool) -> bool {
    !required || state.arrows > 0 || offhand_arrow(state).is_some() || reserve_slot(state).is_some()
}

pub(crate) fn debit(state: &mut Recruit, required: bool, infinity: bool) -> Option<bool> {
    if !required {
        return Some(false);
    }
    if let Some((_, stack)) = offhand_arrow(state) {
        if !infinity {
            let count = stack_count(stack)?;
            state.equipment[1] = if count == 1 {
                None
            } else {
                Some(with_stack_count(stack, count - 1)?)
            };
        }
        return Some(!infinity);
    }
    if let Some(slot) = reserve_slot(state) {
        if !infinity {
            let stack = &state.spare_equipment[slot];
            let count = stack_count(stack)?;
            if count == 1 {
                state.spare_equipment.remove(slot);
            } else {
                state.spare_equipment[slot] = with_stack_count(stack, count - 1)?;
            }
        }
        return Some(!infinity);
    }
    state.debit_arrow(required, infinity)
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Effect {
    id: String,
    duration: i32,
    amplifier: u8,
}

/// Vanilla spectral arrows glow for 200 ticks. Ordinary timed potion effects
/// on tipped arrows last one eighth of their potion duration (minimum one).
/// Instant effects require the native attributed potion application operation.
fn timed_effect(id: String, duration: i32, amplifier: u8) -> Option<Effect> {
    if matches!(
        id.as_str(),
        "minecraft:instant_health" | "minecraft:instant_damage"
    ) {
        return None;
    }
    Some(Effect {
        id,
        duration: if duration == -1 {
            -1
        } else {
            (duration / 8).max(1)
        },
        amplifier,
    })
}

pub(crate) fn effects(state: &Recruit) -> Vec<Effect> {
    match selected(state) {
        (ArrowKind::Spectral, _) => vec![Effect {
            id: "minecraft:glowing".into(),
            duration: 200,
            amplifier: 0,
        }],
        (ArrowKind::Tipped, Some(stack)) => INSPECTION
            .get()
            .and_then(|inspection| inspection.potion_effects(stack))
            .unwrap_or_default()
            .into_iter()
            .filter_map(|effect| timed_effect(effect.id, effect.duration, effect.amplifier))
            .collect(),
        _ => Vec::new(),
    }
}

pub(crate) fn apply(enemy: Entity<'_>, effects: &[Effect]) {
    for effect in effects {
        let _ = enemy.add_effect(&effect.id, effect.duration, effect.amplifier, false, true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reserve_debits_one_arrow_without_losing_the_saved_stack() {
        for class in [Class::Bowman, Class::Crossbowman] {
            let mut recruit = Recruit::new(class, [0.; 3]);
            recruit.arrows = 0;
            let arrow = crate::model::stack("minecraft:spectral_arrow").unwrap();
            assert!(recruit.stock_equipment(with_stack_count(&arrow, 3).unwrap()));
            assert!(available(&recruit, true));
            assert_eq!(
                selected(&recruit).0,
                if class == Class::Bowman {
                    ArrowKind::Spectral
                } else {
                    ArrowKind::Plain
                }
            );
            assert_eq!(debit(&mut recruit, true, false), Some(true));
            let saved = Recruit::decode(&recruit.encode()).unwrap();
            assert_eq!(stack_count(&saved.spare_equipment[0]), Some(2));
        }
    }

    #[test]
    fn flame_uses_selected_ammunition_before_consumption() {
        use fastnbt::Value;
        use std::collections::HashMap;

        let enchanted = |id: &str| {
            fastnbt::to_bytes(&HashMap::from([
                ("id", Value::String(id.into())),
                ("count", Value::Int(1)),
                (
                    "components",
                    Value::Compound(HashMap::from([(
                        "minecraft:enchantments".into(),
                        Value::Compound(HashMap::from([("minecraft:flame".into(), Value::Int(1))])),
                    )])),
                ),
            ]))
            .ok()
        };
        for class in [Class::Bowman, Class::Nomad, Class::Crossbowman] {
            let mut recruit = Recruit::new(class, [0.; 3]);
            recruit.equipment[0] = enchanted("minecraft:bow");
            assert!(!flame(&recruit));
            recruit.equipment[1] = enchanted("minecraft:tipped_arrow");
            let burning = flame(&recruit);
            assert_eq!(burning, class != Class::Crossbowman);
            if burning {
                assert_eq!(debit(&mut recruit, true, false), Some(true));
                assert!(!flame(&recruit));
            }
        }
    }

    #[test]
    fn bows_use_held_arrow_but_crossbows_always_fire_plain() {
        for class in [Class::Bowman, Class::Nomad, Class::Crossbowman] {
            let mut recruit = Recruit::new(class, [0.; 3]);
            assert_eq!(selected(&recruit).0, ArrowKind::Plain);
            for (id, kind) in [
                ("minecraft:spectral_arrow", ArrowKind::Spectral),
                ("minecraft:tipped_arrow", ArrowKind::Tipped),
                ("minecraft:arrow", ArrowKind::Plain),
                ("minecraft:firework_rocket", ArrowKind::Plain),
            ] {
                recruit.equipment[1] = fastnbt::to_bytes(&std::collections::HashMap::from([
                    ("id", fastnbt::Value::String(id.into())),
                    ("count", fastnbt::Value::Int(1)),
                ]))
                .ok();
                assert_eq!(
                    selected(&recruit).0,
                    if class == Class::Crossbowman {
                        ArrowKind::Plain
                    } else {
                        kind
                    }
                );
                assert_eq!(
                    accepts_special_arrow(class, id),
                    class != Class::Crossbowman && kind != ArrowKind::Plain
                );
                if kind == ArrowKind::Spectral && class != Class::Crossbowman {
                    assert_eq!(
                        effects(&recruit),
                        vec![Effect {
                            id: "minecraft:glowing".into(),
                            duration: 200,
                            amplifier: 0
                        }]
                    );
                }
            }
        }
    }

    #[test]
    fn timed_potion_duration_is_scaled_and_instant_effects_are_not_faked() {
        let poison = |duration| timed_effect("minecraft:poison".into(), duration, 2);
        assert_eq!(
            poison(900),
            Some(Effect {
                id: "minecraft:poison".into(),
                duration: 112,
                amplifier: 2
            })
        );
        assert_eq!(poison(2).map(|e| e.duration), Some(1));
        assert_eq!(poison(-1).map(|e| e.duration), Some(-1));
        assert!(timed_effect("minecraft:instant_damage".into(), 1, 0).is_none());
        assert!(timed_effect("minecraft:instant_health".into(), 1, 0).is_none());
    }

    #[test]
    fn required_held_ammo_is_consumed_before_plain_reserve_unless_infinity() {
        let mut recruit = Recruit::new(Class::Bowman, [0.; 3]);
        recruit.equipment[1] = fastnbt::to_bytes(&std::collections::HashMap::from([
            (
                "id",
                fastnbt::Value::String("minecraft:spectral_arrow".into()),
            ),
            ("count", fastnbt::Value::Int(1)),
        ]))
        .ok();
        recruit.arrows = 0;
        assert_eq!(debit(&mut recruit, false, false), Some(false));
        assert_eq!(debit(&mut recruit, true, true), Some(false));
        assert_eq!(selected(&recruit).0, ArrowKind::Spectral);
        assert_eq!(debit(&mut recruit, true, false), Some(true));
        assert!(recruit.equipment[1].is_none());
        assert_eq!(debit(&mut recruit, true, false), None);
        recruit.arrows = 1;
        assert_eq!(debit(&mut recruit, true, false), Some(true));
        assert_eq!(recruit.arrows, 0);
    }
}
