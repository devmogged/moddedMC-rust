//! Alex's Caves 2.0.2 BubbledEffect and the LivingEntity air recovery injection.

use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    abi::{EntityChange, SET_MOTION},
    content::World,
    effects::{
        self, EFFECT_IMMUNE_TO_ORDINARY_CURES, EFFECT_PREVENTS_AIR_RECOVERY, EffectCategory,
        EffectInstance,
    },
    entities::{self, EntitiesExtension, Entity},
    tags,
};

use crate::mob_catalog::logical_entity_id;

pub(crate) const ID: &str = "alexscaves:bubbled";
const RESISTS: &str = "alexscaves:resists_bubbled";

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    effects::require()?.require_custom_effects()?;
    effects::require_breathing()?;
    entities::require()?.require_extension(EntitiesExtension::Damage)?;
    tags::require()?;
    Ok(())
}

pub(crate) fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    effects::require()
        .map_err(missing)?
        .register_custom_effect(reg, ID, EffectCategory::Harmful, 0x21_b5_ff, &[], tick)?;
    effects::require_breathing().map_err(missing)?.configure(
        reg,
        ID,
        EFFECT_PREVENTS_AIR_RECOVERY | EFFECT_IMMUNE_TO_ORDINARY_CURES,
    )
}

fn tick(world: World<'_>, entity: Entity<'_>, _effect: EffectInstance) -> bool {
    let (Ok(breathing), Some(view), Ok(tags)) =
        (effects::require_breathing(), entity.view(), tags::require())
    else {
        return true;
    };
    let Some(breath) = breathing.state(entity) else {
        return true;
    };
    let kind = logical_entity_id(entity);
    let aquatic = breath.can_breathe_underwater
        || matches!(
            kind,
            "alexscaves:deep_one"
                | "alexscaves:deep_one_knight"
                | "alexscaves:deep_one_mage"
                | "alexscaves:mine_guardian"
                | "alexscaves:tremorzilla"
                | "alexscaves:gossamer_worm"
                | "alexscaves:hullbreaker"
                | "alexscaves:lanternfish"
                | "alexscaves:radgill"
                | "alexscaves:sea_pig"
                | "alexscaves:sweetish_fish"
                | "alexscaves:trilocaris"
                | "alexscaves:tripodfish"
                | "minecraft:dolphin"
        )
        || tags.contains("entity_type", "minecraft:sensitive_to_impaling", kind);
    let mut motion = view.motion;
    if aquatic {
        if !tags.contains("entity_type", RESISTS, kind) {
            breathing.set_signed_air(entity, breath.maximum);
            if !view.on_ground {
                motion[1] -= 0.08;
                set_motion(entity, motion);
            }
        }
    } else if !breath.water_breathing_effect && !breath.invulnerable_player {
        motion[0] *= f64::from(0.8_f32);
        motion[2] *= f64::from(0.8_f32);
        set_motion(entity, motion);
        let remaining = breath.air.saturating_sub(2).max(-20);
        if breathing.set_signed_air(entity, remaining)
            && remaining == -20
            && breathing.state(entity).is_some_and(|now| now.air == -20)
        {
            breathing.set_signed_air(entity, 0);
            bubble_burst(world, view.position, motion);
            entity.hurt("minecraft:drown", 2.0);
        }
    }
    true
}

fn set_motion(entity: Entity<'_>, motion: [f64; 3]) {
    entity.change(&EntityChange {
        mask: SET_MOTION,
        motion,
        ..Default::default()
    });
}

fn bubble_burst(world: World<'_>, position: [f64; 3], motion: [f64; 3]) {
    let Ok(fx) = effects::require() else {
        return;
    };
    for _ in 0..8 {
        let mut offset = position;
        for point in &mut offset {
            let (Some(a), Some(b)) = (world.random_double(), world.random_double()) else {
                return;
            };
            *point += a - b;
        }
        fx.particles(world, "minecraft:bubble", offset, motion, 1., 0);
    }
}
