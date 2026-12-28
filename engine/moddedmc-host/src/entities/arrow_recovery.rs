//! Existing native controlled-arrow recovery interface and callback implementations.

use std::{
    ffi::c_void,
    sync::{Arc, atomic::Ordering},
};

use moddedmc_api::abi::{self, Str, WorldRef};
use pumpkin_core::entity::{Entity, EntityBase};
use pumpkin_util::math::position::BlockPos;

use crate::content::{entity, shared, world};

use super::{
    ControlledTargets, controlled_projectile_trace, finite, hurt_from, live_controlled_projectile,
};

pub static ARROW_RECOVERY: abi::ArrowRecoveryV1Impact = abi::ArrowRecoveryV1Impact {
    base: abi::ArrowRecoveryV1Damage {
        base: abi::ArrowRecoveryV1Typed {
            base: abi::ArrowRecoveryV1 {
                size: std::mem::size_of::<abi::ArrowRecoveryV1Impact>(),
                step_recoverable_arrow,
            },
            spawn_typed_arrow,
            apply_arrow_effects,
        },
        modify_arrow_damage,
    },
    hurt_arrow,
};

unsafe extern "C" fn hurt_arrow(
    raw: abi::EntityRef,
    direct: abi::EntityRef,
    causing: abi::EntityRef,
    amount: f32,
    fire_ticks: u32,
) -> bool {
    use pumpkin_core::entity::projectile::arrow::ArrowEntity;
    if !amount.is_finite() || amount < 0.0 || fire_ticks > 12000 {
        return false;
    }
    // SAFETY: all three entity references are borrowed for the call.
    let (Some(target), Some(arrow), Some(shooter)) =
        (unsafe { entity(raw) }, unsafe { entity(direct) }, unsafe {
            entity(causing)
        })
    else {
        return false;
    };
    let carrier = target.get_entity();
    let world = carrier.world.load();
    if arrow.cast_any().downcast_ref::<ArrowEntity>().is_none()
        || !live_controlled_projectile(arrow.get_entity())
        || !Arc::ptr_eq(&world, &arrow.get_entity().world.load())
        || !Arc::ptr_eq(&world, &shooter.get_entity().world.load())
    {
        return false;
    }
    let previous = carrier.fire_ticks.load(Ordering::Relaxed);
    if fire_ticks != 0 {
        target.set_on_fire_for(fire_ticks as f32 / 20.0);
    }
    // SAFETY: the references and static damage key are valid for the synchronous call.
    let accepted = unsafe { hurt_from(raw, direct, causing, Str::from("minecraft:arrow"), amount) };
    if !accepted && fire_ticks != 0 {
        carrier.fire_ticks.store(previous, Ordering::Relaxed);
    }
    accepted
}

unsafe extern "C" fn modify_arrow_damage(
    raw: abi::EntityRef,
    victim: abi::EntityRef,
    base: f64,
) -> f64 {
    use pumpkin_core::{
        enchantment::helper::EnchantmentHelper, entity::projectile::arrow::ArrowEntity,
    };
    use pumpkin_data::enchantment::Enchantment;
    // SAFETY: the controlled arrow and victim are borrowed for this call.
    let (Some(arrow), Some(victim)) = (unsafe { entity(raw) }, unsafe { entity(victim) }) else {
        return f64::NAN;
    };
    let Some(arrow) = arrow.cast_any().downcast_ref::<ArrowEntity>() else {
        return f64::NAN;
    };
    if !base.is_finite()
        || arrow
            .entity
            .controlled_projectile_lease
            .load(Ordering::Relaxed)
            <= 0
        || !Arc::ptr_eq(
            &arrow.entity.world.load(),
            &victim.get_entity().world.load(),
        )
    {
        return f64::NAN;
    }
    let weapon = arrow
        .weapon
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let Some(weapon) = weapon.as_ref() else {
        return base;
    };
    let mut damage = EnchantmentHelper::modify_damage_against(
        weapon,
        base,
        Some(victim.get_entity().entity_type),
    );
    let power = weapon.get_enchantment_level(&Enchantment::POWER);
    if power > 0 {
        Enchantment::POWER.modify_damage(power, &mut damage);
    }
    damage
}

unsafe extern "C" fn spawn_typed_arrow(
    raw: WorldRef,
    shooter: abi::EntityRef,
    position: abi::Vec3,
    velocity: abi::Vec3,
    ammunition: Str,
    weapon: Str,
) -> i32 {
    use pumpkin_core::entity::projectile::arrow::{ArrowEntity, ArrowPickup};
    use pumpkin_data::{item::Item, item_stack::ItemStack};
    // SAFETY: the world and shooter are borrowed for the synchronous launch.
    let (Some(world), Some(shooter), Some(position), Some(velocity)) = (
        unsafe { world(raw) }.and_then(shared),
        unsafe { entity(shooter) }.map(EntityBase::get_entity),
        finite(position),
        finite(velocity),
    ) else {
        return -1;
    };
    if !shooter.is_alive()
        || !Arc::ptr_eq(&world, &shooter.world.load())
        || world
            .get_block_state_id_if_loaded(&BlockPos::floored_v(position))
            .is_none()
    {
        return -1;
    }
    let stack = if ammunition.len == 0 {
        ItemStack::new(1, &Item::ARROW)
    } else {
        let Some(stack) = crate::stacks::read_exact_stack(ammunition) else {
            return -1;
        };
        if stack.is_empty()
            || ![
                Item::ARROW.id,
                Item::TIPPED_ARROW.id,
                Item::SPECTRAL_ARROW.id,
            ]
            .contains(&stack.item.id)
        {
            return -1;
        }
        stack
    };
    let Some(weapon) = crate::stacks::read_exact_stack(weapon).filter(|stack| {
        !stack.is_empty() && [Item::BOW.id, Item::CROSSBOW.id].contains(&stack.item.id)
    }) else {
        return -1;
    };
    let arrow = ArrowEntity::new_with_item(
        Entity::new(
            world.clone(),
            position,
            ArrowEntity::entity_type_for_item(stack.item),
        ),
        Some(shooter),
        &stack,
        ArrowPickup::Disallowed,
    );
    let base = arrow.get_entity();
    base.set_rotation(
        velocity.x.atan2(velocity.z).to_degrees() as f32,
        velocity.y.atan2(velocity.x.hypot(velocity.z)).to_degrees() as f32,
    );
    base.set_velocity(velocity);
    base.controlled_projectile_lease.store(3, Ordering::Relaxed);
    base.set_has_no_gravity(true);
    let id = base.entity_id;
    *arrow
        .weapon
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(weapon.copy_with_count(1));
    arrow.apply_on_projectile_spawned(&stack);
    if world.spawn_entity(Arc::new(arrow)) {
        id
    } else {
        -1
    }
}

unsafe extern "C" fn apply_arrow_effects(raw: abi::EntityRef, victim: abi::EntityRef) -> bool {
    use pumpkin_core::entity::projectile::arrow::ArrowEntity;
    // SAFETY: both entity handles are borrowed for this effect callback.
    let (Some(arrow), Some(victim)) = (unsafe { (entity(raw), entity(victim)) }) else {
        return false;
    };
    let (Some(arrow), Some(living)) = (
        arrow.cast_any().downcast_ref::<ArrowEntity>(),
        victim.get_living_entity(),
    ) else {
        return false;
    };
    if arrow
        .entity
        .controlled_projectile_lease
        .load(Ordering::Relaxed)
        == 0
        || !living.entity.is_alive()
        || !Arc::ptr_eq(&arrow.entity.world.load(), &living.entity.world.load())
    {
        return false;
    }
    arrow.do_post_hurt_effects(living, victim);
    true
}

unsafe extern "C" fn step_recoverable_arrow(
    raw: abi::EntityRef,
    velocity: abi::Vec3,
    ammunition: Str,
    context: *const c_void,
    filter: abi::ProjectileFilter,
    out: *mut abi::ControlledProjectileContact,
) -> i32 {
    use pumpkin_core::entity::projectile::{ProjectileHit, arrow::ArrowEntity};
    use pumpkin_data::{item::Item, item_stack::ItemStack};
    // SAFETY: the arrow and contact output are borrowed for the call.
    let (Some(arrow), Some(velocity), Some(out)) = (
        (unsafe { entity(raw) }).and_then(|base| base.cast_any().downcast_ref::<ArrowEntity>()),
        finite(velocity),
        unsafe { out.as_mut() },
    ) else {
        return -1;
    };
    let Some((hit, region, position)) = controlled_projectile_trace(
        arrow,
        velocity,
        context,
        filter,
        ControlledTargets::Living,
        0.3,
        false,
    ) else {
        return -1;
    };
    *out = abi::ControlledProjectileContact {
        position: abi::Vec3([position.x, position.y, position.z]),
        target: -1,
        region: -1,
        damage_multiplier: 1.0,
        block: abi::Pos::default(),
        world_border: false,
    };
    match hit {
        None => 0,
        Some(ProjectileHit::Block {
            pos, world_border, ..
        }) => {
            out.block = crate::native::pos(pos);
            out.world_border = world_border;
            if world_border {
                return 1;
            }
            let stack = if ammunition.len == 0 {
                ItemStack::new(1, &Item::ARROW)
            } else {
                let Some(stack) = crate::stacks::read_exact_stack(ammunition) else {
                    return 1;
                };
                stack
            };
            if arrow.embed_controlled(pos, stack) {
                3
            } else {
                1
            }
        }
        Some(ProjectileHit::Entity {
            entity, multiplier, ..
        }) => {
            out.target = entity.get_entity().entity_id;
            out.region = region.and_then(|r| i32::try_from(r).ok()).unwrap_or(-1);
            out.damage_multiplier = multiplier;
            2
        }
    }
}
