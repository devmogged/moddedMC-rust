//! Held ammunition selection and native controlled-arrow context.
use std::sync::OnceLock;

use moddedmc_api::{
    InterfaceUnavailable,
    projectile_world::{self, ProjectileContext},
};

use crate::model::{Class, Recruit, item_id};

pub(crate) static PROJECTILES: OnceLock<ProjectileContext> = OnceLock::new();

pub(crate) fn initialize() -> Result<(), InterfaceUnavailable> {
    let _ = PROJECTILES.set(projectile_world::require_context()?);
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

/// BowmanEntity.java:155-163, 216-224 passes getProjectile's actual stack to
/// vanilla. NomadEntity.java:36 inherits this; CrossbowWeapon.java:58-60
/// explicitly constructs a plain arrow, irrespective of held ammunition.
pub(crate) fn selected(state: &Recruit) -> (ArrowKind, Option<&[u8]>) {
    if matches!(state.class, Class::Bowman | Class::Nomad)
        && let Some(stack) = state.equipment[1].as_deref()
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

/// The draw gate and debit use the same ammunition selection.
pub(crate) fn available(state: &Recruit, required: bool) -> bool {
    !required || state.arrows > 0 || selected(state).1.is_some()
}

/// The port's offhand holds one arrow. Debit that slot before the plain
/// reserve when ammunition is required, preserving the source Infinity rule.
pub(crate) fn debit(state: &mut Recruit, required: bool, infinity: bool) -> Option<bool> {
    if !required {
        return Some(false);
    }
    if selected(state).1.is_some() {
        if infinity {
            return Some(false);
        }
        state.equipment[1] = None;
        return Some(true);
    }
    state.debit_arrow(required, infinity)
}

#[cfg(test)]
mod tests {
    use super::*;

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
                assert_eq!(
                    selected(&recruit).1,
                    if class != Class::Crossbowman && id != "minecraft:firework_rocket" {
                        recruit.equipment[1].as_deref()
                    } else {
                        None
                    }
                );
            }
        }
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
