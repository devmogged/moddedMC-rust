//! Held ammunition selection and native controlled-arrow context.
use std::sync::OnceLock;

use moddedmc_api::{
    InterfaceUnavailable,
    projectile_world::{self, ProjectileContext},
};

use crate::model::{Class, Recruit, item_id, stack_count, with_stack_count};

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
                crate::inventory::take_supply_stack(state, slot)?;
            } else {
                state.spare_equipment[slot] = with_stack_count(stack, count - 1)?;
            }
        }
        return Some(!infinity);
    }
    state.debit_arrow(required, infinity)
}
