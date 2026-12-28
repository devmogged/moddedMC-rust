//! Native living fire and status effect callbacks.

use std::sync::{Arc, atomic::Ordering};

use moddedmc_api::abi::{self, Str};
use pumpkin_data::{effect::StatusEffect, potion::Effect};
use pumpkin_util::math::{boundingbox::BoundingBox, vector3::Vector3};

use crate::content::entity;

pub static LIVING_FIRE_STATE: abi::LivingFireStateV1 = abi::LivingFireStateV1 {
    size: std::mem::size_of::<abi::LivingFireStateV1>(),
    burning: living_fire_state,
};

unsafe extern "C" fn living_fire_state(raw: abi::EntityRef) -> i32 {
    // SAFETY: the caller lends a native entity handle for this read.
    let Some(base) = (unsafe { entity(raw) }) else {
        return -1;
    };
    let actor = base.get_entity();
    if actor.is_removed() || base.get_living_entity().is_none() {
        return -1;
    }
    // is_on_fire alone deliberately hides fire on immune actors.
    i32::from(actor.is_on_fire() || actor.fire_ticks.load(Ordering::Relaxed) > 0)
}

pub static LIVING_AREA_EFFECTS: abi::LivingAreaEffectsV1 = abi::LivingAreaEffectsV1 {
    size: size_of::<abi::LivingAreaEffectsV1>(),
    apply: apply_living_area_effects,
};

// Only complete, valid requests enter the world. There is no caller-provided
// radius from an arbitrary center and no callback or reentrant mod code under an index lock.
#[allow(clippy::too_many_arguments)]
unsafe extern "C" fn apply_living_area_effects(
    raw: abi::EntityRef,
    expansion: abi::Vec3,
    names: *const Str,
    count: usize,
    duration: i32,
    amplifier: u8,
    ambient: bool,
    visible: bool,
) -> bool {
    if !(1..=abi::MAX_LIVING_AREA_EFFECTS).contains(&count)
        || names.is_null()
        || !names.is_aligned()
        || !(1..=1_000_000).contains(&duration)
        || !expansion
            .0
            .iter()
            .all(|n| (0.0..=abi::MAX_LIVING_EFFECT_INFLATION).contains(n))
    {
        return false;
    }
    // SAFETY: the caller provided a borrowed entity and a readable descriptor array.
    let Some(emitter) = (unsafe { entity(raw) }) else {
        return false;
    };
    let emitter = emitter.get_entity();
    if emitter.is_removed() {
        return false;
    }
    let body = emitter.bounding_box.load();
    let lo = [body.min.x, body.min.y, body.min.z];
    let hi = [body.max.x, body.max.y, body.max.z];
    if !(0..3)
        .all(|i| lo[i].is_finite() && hi[i].is_finite() && (0.0..=32.0).contains(&(hi[i] - lo[i])))
    {
        return false;
    }
    // SAFETY: the descriptor array and each ID's bytes are borrowed for this call.
    let Some(kinds) =
        (unsafe { checked_area_effect_ids(std::slice::from_raw_parts(names, count)) })
    else {
        return false;
    };
    let radius = Vector3::new(expansion.0[0], expansion.0[1], expansion.0[2]);
    let area = BoundingBox::new(body.min - radius, body.max + radius);
    let world = emitter.world.load_full();
    // Native spatial index snapshots matching actor objects plus players exactly
    // once before applying any effects. No mod-side growing list or skip/rescan.
    let mut targets = world.get_all_at_box(&area);
    // A plugin could register a live player in both world registries. Deduplicate
    // the native snapshot in place; no second actor-sized allocation or mod callback.
    // Pulses use ascending in-world ID order; callers must not assume insertion order.
    targets.sort_unstable_by_key(|target| target.get_entity().entity_id);
    targets.dedup_by_key(|target| target.get_entity().entity_id);
    for target in targets {
        let entity = target.get_entity();
        if entity.entity_id == emitter.entity_id {
            continue;
        }
        let Some(living) = target.get_living_entity() else {
            continue;
        };
        for &effect_type in &kinds {
            // A preceding effect can move/remove an actor; never act across worlds.
            if entity.is_removed() || !Arc::ptr_eq(&world, &entity.world.load()) {
                break;
            }
            let effect = Effect {
                effect_type,
                duration,
                amplifier,
                ambient,
                show_particles: visible,
                show_icon: visible,
                blend: false,
            };
            if let Some(player) = target.get_player() {
                player.add_effect(effect);
            } else {
                living.add_effect(effect);
            }
        }
    }
    true
}

// SAFETY: every non-null, in-range name pointer must refer to its declared readable bytes.
unsafe fn checked_area_effect_ids(names: &[Str]) -> Option<Vec<&'static StatusEffect>> {
    if !(1..=abi::MAX_LIVING_AREA_EFFECTS).contains(&names.len()) {
        return None;
    }
    let mut kinds = Vec::with_capacity(names.len());
    for name in names {
        if name.ptr.is_null() || !(1..=256).contains(&name.len) {
            return None;
        }
        // SAFETY: the descriptor is a checked, call-scoped string borrow.
        let kind = pumpkin_core::entity::effect::resolve_status_effect(unsafe { name.str() })?;
        if kinds.contains(&kind) {
            return None;
        }
        kinds.push(kind);
    }
    Some(kinds)
}

pub unsafe extern "C" fn add_effect(
    raw: abi::EntityRef,
    effect: Str,
    duration: i32,
    amplifier: u8,
    ambient: bool,
    visible: bool,
) -> bool {
    // SAFETY: forwards the same borrowed handles for this call.
    unsafe { add_effect_with_flags(raw, effect, duration, amplifier, ambient, visible, visible) }
}

pub unsafe extern "C" fn add_effect_with_flags(
    raw: abi::EntityRef,
    effect: Str,
    duration: i32,
    amplifier: u8,
    ambient: bool,
    show_particles: bool,
    show_icon: bool,
) -> bool {
    // SAFETY: the entity is live and the id is borrowed for the call.
    let (Some(base), name) = (unsafe { entity(raw) }, unsafe { effect.str() }) else {
        return false;
    };
    let Some(effect_type) = pumpkin_core::entity::effect::resolve_status_effect(name) else {
        return false;
    };
    let effect = Effect {
        effect_type,
        duration,
        amplifier,
        ambient,
        show_particles,
        show_icon,
        blend: false,
    };
    if let Some(player) = base.get_player() {
        player.add_effect(effect);
    } else if let Some(living) = base.get_living_entity() {
        living.add_effect(effect);
    } else {
        return false;
    }
    true
}

pub unsafe extern "C" fn has_effect(raw: abi::EntityRef, effect: Str) -> bool {
    // SAFETY: the entity and effect id are borrowed for this call.
    let (Some(base), name) = (unsafe { entity(raw) }, unsafe { effect.str() }) else {
        return false;
    };
    let Some(effect) = pumpkin_core::entity::effect::resolve_status_effect(name) else {
        return false;
    };
    base.get_player().map_or_else(
        || {
            base.get_living_entity()
                .is_some_and(|living| living.has_effect(effect))
        },
        |player| player.has_effect(effect),
    )
}

#[cfg(test)]
mod living_area_effect_tests {
    use super::{Str, checked_area_effect_ids};
    #[test]
    fn mixed_invalid_and_alias_duplicates_never_admit_a_partial_pulse() {
        let names = [
            Str::from("minecraft:poison"),
            Str::from("minecraft:nausea"),
            Str::from("minecraft:blindness"),
        ];
        // SAFETY: all names in these arrays are valid static string borrows.
        unsafe {
            assert!(matches!(
                checked_area_effect_ids(&names).as_deref(),
                Some([first, second, third])
                    if first.id != second.id && first.id != third.id && second.id != third.id
            ));
            assert!(
                checked_area_effect_ids(&[names[0], Str::from("missing:no_such_status")]).is_none()
            );
            assert!(checked_area_effect_ids(&[names[0], Str::from("poison")]).is_none());
            assert!(checked_area_effect_ids(&[]).is_none());
            assert!(checked_area_effect_ids(&[Str::EMPTY]).is_none());
            assert!(checked_area_effect_ids(&[names[0]; 9]).is_none());
        }
    }
}
