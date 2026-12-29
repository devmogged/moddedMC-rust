//! Existing game-entity projectile creation and native spawn callbacks.

use std::sync::{Arc, PoisonError, atomic::Ordering};

use moddedmc_api::abi::{self, Str, WorldRef};
use pumpkin_core::entity::{Entity, EntityBase, r#type::from_type};
use pumpkin_data::entity::EntityType;
use pumpkin_util::math::position::BlockPos;
use uuid::Uuid;

use crate::content::{entity, shared, world};

use super::finite;

pub unsafe extern "C" fn spawn_projectile(
    raw: WorldRef,
    kind: Str,
    owner: i32,
    target: i32,
    position: abi::Vec3,
    velocity: abi::Vec3,
) -> i32 {
    // SAFETY: same borrowed inputs as this entry point.
    unsafe { spawn_projectile_inner(raw, kind, owner, target, position, velocity, false) }
}

pub unsafe extern "C" fn spawn_controlled_projectile(
    raw: WorldRef,
    kind: Str,
    owner: i32,
    position: abi::Vec3,
    velocity: abi::Vec3,
) -> i32 {
    if owner < 0 {
        return -1;
    }
    // SAFETY: same borrowed inputs as this entry point.
    unsafe { spawn_projectile_inner(raw, kind, owner, -1, position, velocity, true) }
}

pub unsafe extern "C" fn spawn_ownerless_controlled(
    raw: WorldRef,
    kind: Str,
    position: abi::Vec3,
    velocity: abi::Vec3,
) -> i32 {
    // SAFETY: same borrowed inputs as the owned entry point.
    unsafe { spawn_projectile_inner(raw, kind, -1, -1, position, velocity, true) }
}

fn read_native_arrow(raw: Str) -> Option<pumpkin_data::item_stack::ItemStack> {
    use pumpkin_core::item::items::projectile_weapon::ProjectileWeaponItem;
    let stack = crate::stacks::read_exact_stack(raw)?;
    (!stack.is_empty() && ProjectileWeaponItem::is_arrow(stack.item)).then_some(stack)
}

pub unsafe extern "C" fn native_arrow_ammo_kind(raw: Str) -> i32 {
    use pumpkin_core::entity::projectile::arrow::ArrowEntity;
    use pumpkin_data::item::Item;
    let Some(stack) = read_native_arrow(raw) else {
        return -1;
    };
    i32::from(
        ![Item::ARROW.id, Item::TIPPED_ARROW.id].contains(&stack.item.id)
            || ArrowEntity::get_effect_color(&stack) != -1,
    )
}

pub unsafe extern "C" fn spawn_native_arrow(
    raw: WorldRef,
    shooter: abi::EntityRef,
    shot: *const abi::NativeArrowShot,
) -> i32 {
    use pumpkin_core::entity::projectile::arrow::{ArrowEntity, ArrowPickup};
    // SAFETY: the world, shooter, descriptor and saved stacks are borrowed for this call.
    let (Some(world), Some(shooter), Some(shot)) =
        (unsafe { (world(raw).and_then(shared), entity(shooter), shot.as_ref()) })
    else {
        return -1;
    };
    let (Some(position), Some(velocity), Some(ammunition)) = (
        finite(shot.position),
        finite(shot.velocity),
        read_native_arrow(shot.ammunition),
    ) else {
        return -1;
    };
    let shooter = shooter.get_entity();
    if !shooter.is_alive()
        || !Arc::ptr_eq(&world, &shooter.world.load())
        || !(0.0..=64.0).contains(&shot.damage_multiplier)
        || world
            .get_block_state_id_if_loaded(&BlockPos::floored_v(position))
            .is_none()
    {
        return -1;
    }
    let pickup = match shot.pickup {
        0 => ArrowPickup::Disallowed,
        1 => ArrowPickup::Allowed,
        2 => ArrowPickup::CreativeOnly,
        _ => return -1,
    };
    let ammunition = ammunition.copy_with_count(1);
    let carrier = Entity::new(
        world.clone(),
        position,
        ArrowEntity::entity_type_for_item(ammunition.item),
    );
    let arrow = if shot.weapon.len == 0 {
        ArrowEntity::new_with_item(carrier, Some(shooter), &ammunition, pickup)
    } else {
        let Some(weapon) = crate::stacks::read_exact_stack(shot.weapon).filter(|s| !s.is_empty())
        else {
            return -1;
        };
        ArrowEntity::new_shot_with_weapon(carrier, shooter, &ammunition, &weapon, pickup)
    };
    let base = arrow.get_entity();
    base.set_rotation(
        velocity.x.atan2(velocity.z).to_degrees() as f32,
        velocity.y.atan2(velocity.x.hypot(velocity.z)).to_degrees() as f32,
    );
    base.set_velocity(velocity);
    arrow.set_base_damage(arrow.get_base_damage() * shot.damage_multiplier);
    arrow.apply_on_projectile_spawned(&ammunition);
    let id = base.entity_id;
    if world.spawn_entity(Arc::new(arrow)) {
        id
    } else {
        -1
    }
}

pub unsafe extern "C" fn throw_native_splash(
    raw: WorldRef,
    shooter: abi::EntityRef,
    shot: *const abi::NativeSplashShot,
) -> i32 {
    use pumpkin_core::entity::projectile::splash_potion::SplashPotionEntity;
    use pumpkin_data::item::Item;

    // SAFETY: the world, shooter, descriptor and saved stack are borrowed for this call.
    let (Some(world), Some(shooter), Some(shot)) =
        (unsafe { (world(raw).and_then(shared), entity(shooter), shot.as_ref()) })
    else {
        return -1;
    };
    let (Some(position), Some(direction), Some(stack)) = (
        finite(shot.position),
        finite(shot.direction),
        crate::stacks::read_exact_stack(shot.stack),
    ) else {
        return -1;
    };
    let shooter = shooter.get_entity();
    if stack.item != &Item::SPLASH_POTION
        || stack.item_count != 1
        || !shooter.is_alive()
        || shooter.is_removed()
        || !Arc::ptr_eq(&world, &shooter.world.load())
        || (position - shooter.pos.load()).length_squared() > 16.0
        || !(f64::EPSILON..=1_048_576.0).contains(&direction.length_squared())
        || !(0.0 < shot.speed && shot.speed <= 16.0)
        || !(0.0..=32.0).contains(&shot.uncertainty)
        || world
            .get_block_state_id_if_loaded(&BlockPos::floored_v(position))
            .is_none()
    {
        return -1;
    }
    let bottle = SplashPotionEntity::new_shot(
        Entity::new(world.clone(), position, &EntityType::SPLASH_POTION),
        shooter,
    );
    bottle.set_item_stack(stack);
    bottle.thrown.set_velocity(
        direction.x,
        direction.y,
        direction.z,
        shot.speed,
        shot.uncertainty,
    );
    let id = bottle.get_entity().entity_id;
    if world.spawn_entity(Arc::new(bottle)) {
        id
    } else {
        -1
    }
}

pub unsafe extern "C" fn spawn_controlled_arrow(
    raw: WorldRef,
    owner: i32,
    position: abi::Vec3,
    velocity: abi::Vec3,
    ammunition: Str,
    weapon: Str,
) -> i32 {
    use pumpkin_core::entity::projectile::arrow::{ArrowEntity, ArrowPickup, custom_arrow_ammo};
    use pumpkin_data::{item::Item, item_stack::ItemStack};

    // SAFETY: the world and stack images are borrowed for the call.
    let (Some(world), Some(position), Some(velocity)) = (
        unsafe { world(raw) }.and_then(shared),
        finite(position),
        finite(velocity),
    ) else {
        return -1;
    };
    let owner_entity = world.get_entity_by_id(owner);
    if (owner != -1 && owner_entity.is_none())
        || world
            .get_block_state_id_if_loaded(&BlockPos::floored_v(position))
            .is_none()
    {
        return -1;
    }
    if (ammunition.len != 0 && ammunition.ptr.is_null())
        || (weapon.len != 0 && weapon.ptr.is_null())
    {
        return -1;
    }
    let ammunition = if ammunition.len == 0 {
        ItemStack::new(1, &Item::ARROW)
    } else {
        let Some(stack) = crate::stacks::read_stack(ammunition) else {
            return -1;
        };
        if stack.is_empty()
            || !([
                Item::ARROW.id,
                Item::SPECTRAL_ARROW.id,
                Item::TIPPED_ARROW.id,
            ]
            .contains(&stack.item.id)
                || custom_arrow_ammo(stack.item).is_some())
        {
            return -1;
        }
        stack.copy_with_count(1)
    };
    let weapon = if weapon.len == 0 {
        None
    } else {
        let Some(stack) = crate::stacks::read_stack(weapon).filter(|stack| !stack.is_empty())
        else {
            return -1;
        };
        Some(stack.copy_with_count(1))
    };
    let arrow = ArrowEntity::new_with_item(
        Entity::new(
            world.clone(),
            position,
            ArrowEntity::entity_type_for_item(ammunition.item),
        ),
        owner_entity.as_deref().map(EntityBase::get_entity),
        &ammunition,
        ArrowPickup::Disallowed,
    );
    *arrow.weapon.write().unwrap_or_else(PoisonError::into_inner) = weapon;
    arrow.entity.set_velocity(velocity);
    arrow.entity.set_rotation(
        velocity.x.atan2(velocity.z).to_degrees() as f32,
        velocity.y.atan2(velocity.x.hypot(velocity.z)).to_degrees() as f32,
    );
    arrow
        .entity
        .controlled_projectile_lease
        .store(3, Ordering::Relaxed);
    arrow.entity.set_has_no_gravity(true);
    let id = arrow.entity.entity_id;
    if world.spawn_entity(Arc::new(arrow)) {
        id
    } else {
        -1
    }
}

#[allow(
    clippy::too_many_lines,
    reason = "Keep projectile validation and spawning together."
)]
unsafe fn spawn_projectile_inner(
    raw: WorldRef,
    kind: Str,
    owner: i32,
    target: i32,
    position: abi::Vec3,
    velocity: abi::Vec3,
    controlled: bool,
) -> i32 {
    use pumpkin_core::entity::projectile::{
        arrow::{ArrowEntity, ArrowPickup, custom_arrow_ammo},
        shulker_bullet::ShulkerBulletEntity,
    };
    // SAFETY: the world and kind are borrowed for this call.
    let (Some(world), Some(position), Some(velocity)) = (
        unsafe { world(raw) }.and_then(shared),
        finite(position),
        finite(velocity),
    ) else {
        return -1;
    };
    // SAFETY: the projectile kind is borrowed for this call.
    let name = unsafe { kind.str() };
    let ammo = (!controlled)
        .then(|| pumpkin_data::item::Item::from_registry_key(name))
        .flatten()
        .filter(|item| custom_arrow_ammo(item).is_some());
    let name = name.strip_prefix("minecraft:").unwrap_or(name);
    if controlled && !matches!(name, "fireball" | "snowball" | "arrow" | "spectral_arrow") {
        return -1;
    }
    if ammo.is_none()
        && !matches!(
            name,
            "arrow"
                | "spectral_arrow"
                | "trident"
                | "fireball"
                | "small_fireball"
                | "dragon_fireball"
                | "wither_skull"
                | "shulker_bullet"
                | "snowball"
                | "egg"
                | "ender_pearl"
                | "experience_bottle"
                | "llama_spit"
                | "wind_charge"
                | "breeze_wind_charge"
        )
    {
        return -1;
    }
    let Some(kind) = ammo
        .map(|_| &EntityType::ARROW)
        .or_else(|| EntityType::from_name(name))
    else {
        return -1;
    };
    let owner_entity = world.get_entity_by_id(owner);
    if owner_entity.is_none() && !(controlled && owner == -1) {
        return -1;
    }
    if world
        .get_block_state_id_if_loaded(&BlockPos::floored_v(position))
        .is_none()
    {
        return -1;
    }
    let owner = owner_entity.as_deref().map(EntityBase::get_entity);
    let projectile: Arc<dyn EntityBase> = if let Some(item) = ammo {
        let arrow = ArrowEntity::new_with_item(
            Entity::new(world.clone(), position, &EntityType::ARROW),
            owner,
            &pumpkin_data::item_stack::ItemStack::new(1, item),
            ArrowPickup::Disallowed,
        );
        arrow.entity.set_rotation(
            velocity.x.atan2(velocity.z).to_degrees() as f32,
            velocity.y.atan2(velocity.x.hypot(velocity.z)).to_degrees() as f32,
        );
        Arc::new(arrow)
    } else if kind == &EntityType::SHULKER_BULLET {
        let Some(owner) = owner else {
            return -1;
        };
        let Some(target) = world.get_entity_by_id(target) else {
            return -1;
        };
        let bullet = ShulkerBulletEntity::new(
            owner,
            target.get_entity(),
            pumpkin_data::block_properties::Axis::Y,
        );
        bullet.entity.set_pos(position);
        Arc::new(bullet)
    } else {
        let projectile = from_type(kind, position, &world, Uuid::new_v4());
        let Some(reference) = projectile.get_projectile_owner() else {
            return -1;
        };
        reference.set_uuid(owner.map(|owner| owner.entity_uuid));
        projectile
    };
    projectile.get_entity().set_velocity(velocity);
    if controlled {
        let base = projectile.get_entity();
        base.controlled_projectile_lease.store(3, Ordering::Relaxed);
        base.set_has_no_gravity(true);
    }
    let id = projectile.get_entity().entity_id;
    if world.spawn_entity(projectile) {
        id
    } else {
        -1
    }
}
