use std::{ptr, sync::Arc};

use moddedmc_api::abi::{self, Str, WorldRef};
use pumpkin_core::{block::blocks::tnt::TNTBlock, entity::EntityBase, world::World};
use pumpkin_data::{FacingExt, block_properties::Facing, item_stack::ItemStack};
use pumpkin_nbt::Nbt;
use pumpkin_util::math::position::BlockPos;

pub static PROJECTILE_WORLD: abi::ProjectileWorldV1 = abi::ProjectileWorldV1 {
    size: size_of::<abi::ProjectileWorldV1>(),
    register_dispense: crate::content::register_dispense,
    prime_tnt,
    spawn_ownerless_controlled: crate::entities::spawn_ownerless_controlled,
};

pub static PROJECTILE_CONTEXT: abi::ProjectileWorldV2 = abi::ProjectileWorldV2 {
    base: abi::ProjectileWorldV1 {
        size: size_of::<abi::ProjectileWorldV2>(),
        register_dispense: crate::content::register_dispense,
        prime_tnt,
        spawn_ownerless_controlled: crate::entities::spawn_ownerless_controlled,
    },
    spawn_controlled_arrow: crate::entities::spawn_controlled_arrow,
    arrow_stacks,
    arrow_post_hurt,
    block_impact,
};

pub static ACTOR_CONTACT: abi::ActorProjectileContactV1 = abi::ActorProjectileContactV1 {
    size: size_of::<abi::ActorProjectileContactV1>(),
    block: actor_block_contact,
    entity: actor_entity_contact,
    sweep: actor_block_sweep,
};

unsafe extern "C" fn actor_block_sweep(
    raw: WorldRef,
    from: abi::Vec3,
    to: abi::Vec3,
    out: *mut abi::ActorProjectileSweep,
) -> bool {
    use pumpkin_util::math::{boundingbox::BoundingBox, vector3::Vector3};
    use pumpkin_world::clip::traverse_blocks;

    if out.is_null()
        || !from
            .0
            .iter()
            .chain(&to.0)
            .all(|axis| axis.abs() <= 30_000_000.0)
    {
        return false;
    }
    // SAFETY: the world handle is borrowed for the synchronous sweep.
    let Some(world) = (unsafe { crate::content::world(raw) }) else {
        return false;
    };
    let [x, y, z] = from.0;
    let from = Vector3::new(x, y, z);
    let [x, y, z] = to.0;
    let to = Vector3::new(x, y, z);
    let delta = to - from;
    if delta.length_squared() > 256.0 {
        return false;
    }
    let hit = traverse_blocks(from, to, |pos| {
        if !world.is_in_height_limit(pos.0.y) {
            return None;
        }
        let state = world.get_block_state_if_loaded(pos);
        let fraction = state.map_or_else(
            || {
                BoundingBox::new_array([0.0; 3], [1.0; 3])
                    .at_pos(*pos)
                    .ray_intersection(from, delta)
            },
            |state| {
                state
                    .get_block_collision_shapes_at(pos)
                    .filter_map(|bounds| bounds.at_pos(*pos).ray_intersection(from, delta))
                    .filter(|fraction| *fraction <= 1.0)
                    .min_by(f64::total_cmp)
            },
        )?;
        (fraction <= 1.0).then_some(abi::ActorProjectileSweep {
            block: crate::native::pos(*pos),
            fraction,
            loaded: state.is_some(),
        })
    });
    let Some(hit) = hit else { return false };
    // SAFETY: the SDK provides a writable output for this call.
    unsafe { out.write(hit) };
    true
}

fn actor_contact_point(
    projectile: &pumpkin_core::entity::Entity,
    point: abi::Vec3,
) -> Option<pumpkin_util::math::vector3::Vector3<f64>> {
    use pumpkin_util::math::vector3::Vector3;
    let [x, y, z] = point.0;
    let pos = projectile.pos.load();
    ([x, y, z].iter().all(|axis| axis.is_finite())
        && (x - pos.x).abs() <= 9.0
        && (y - pos.y).abs() <= 9.0
        && (z - pos.z).abs() <= 9.0)
        .then_some(Vector3::new(x, y, z))
}

unsafe extern "C" fn actor_block_contact(
    raw: abi::EntityRef,
    owner: i32,
    arrow: bool,
    block: abi::Pos,
    point: abi::Vec3,
) -> bool {
    // SAFETY: the projectile handle is borrowed for this call.
    let Some(carrier) =
        (unsafe { crate::content::entity(raw) }).and_then(crate::native_entity::projectile_carrier)
    else {
        return false;
    };
    let Some(point) = actor_contact_point(&carrier.entity, point) else {
        return false;
    };
    let block = crate::content::block_pos(block);
    if (f64::from(block.0.x) - point.x).abs() > 1.000_001
        || (f64::from(block.0.y) - point.y).abs() > 1.000_001
        || (f64::from(block.0.z) - point.z).abs() > 1.000_001
    {
        return false;
    }
    let world = carrier.entity.world.load();
    let owner = world
        .get_entity_by_id(owner)
        .map(|entity| entity.get_entity().entity_uuid);
    carrier.set_projectile_context(owner, arrow);
    pumpkin_core::entity::projectile::controlled_block_impact_at(carrier, &block, &point)
}

unsafe extern "C" fn actor_entity_contact(
    raw: abi::EntityRef,
    owner: abi::EntityRef,
    target: abi::EntityRef,
    point: abi::Vec3,
    damage: f32,
    arrow: bool,
    piercing: bool,
) -> i32 {
    use pumpkin_data::damage::DamageType;
    use std::sync::atomic::Ordering;

    // SAFETY: all entity handles are borrowed for this call.
    let (Some(carrier), Some(owner), Some(target)) = (
        (unsafe { crate::content::entity(raw) }).and_then(crate::native_entity::projectile_carrier),
        unsafe { crate::content::entity(owner) },
        unsafe { crate::content::entity(target) },
    ) else {
        return -1;
    };
    let Some(point) = actor_contact_point(&carrier.entity, point) else {
        return -1;
    };
    let world = carrier.entity.world.load();
    if !damage.is_finite()
        || damage < 0.0
        || !Arc::ptr_eq(&world, &owner.get_entity().world.load())
        || !Arc::ptr_eq(&world, &target.get_entity().world.load())
        || !target.get_entity().is_alive()
    {
        return -1;
    }
    let owner_entity = owner.get_entity();
    carrier.set_projectile_context(Some(owner_entity.entity_uuid), arrow);

    let target_entity = target.get_entity();
    let fire = arrow
        && carrier.entity.is_on_fire()
        && target_entity.entity_type != &pumpkin_data::entity::EntityType::ENDERMAN;
    let fire_ticks = target_entity.fire_ticks.load(Ordering::Relaxed);
    if fire {
        target_entity.set_on_fire_for(5.0);
    }
    let damage_type = if arrow {
        DamageType::ARROW
    } else {
        DamageType::MOB_PROJECTILE
    };
    let accepted = target.damage_with_context(
        target,
        damage,
        damage_type,
        Some(point),
        Some(carrier),
        Some(owner),
    );
    if accepted {
        if arrow
            && !piercing
            && let Some(living) = target.get_living_entity()
        {
            living.set_arrow_count(living.get_arrow_count().saturating_add(1));
        }
        return 1;
    }
    if fire {
        target_entity
            .fire_ticks
            .store(fire_ticks, Ordering::Relaxed);
    }
    i32::from(arrow && !target.projectile_receives_side_effects_on_hit(false)) * 2
}

unsafe extern "C" fn block_impact(raw: abi::EntityRef, block: abi::Pos, point: abi::Vec3) -> bool {
    use pumpkin_core::entity::projectile::controlled_block_impact_at;
    use pumpkin_util::math::vector3::Vector3;
    use std::sync::atomic::Ordering;

    // SAFETY: the projectile is borrowed for the call.
    let Some(projectile) = (unsafe { crate::content::entity(raw) }) else {
        return false;
    };
    let base = projectile.get_entity();
    let [x, y, z] = point.0;
    let point = Vector3::new(x, y, z);
    let block = crate::content::block_pos(block);
    if base.is_removed()
        || base.controlled_projectile_lease.load(Ordering::Relaxed) <= 0
        || ![x, y, z].iter().all(|n| n.is_finite())
        || (base.pos.load() - point).length_squared() > 1.0e-8
    {
        return false;
    }
    if (block.0.x as f64 - x).abs() > 1.000001
        || (block.0.y as f64 - y).abs() > 1.000001
        || (block.0.z as f64 - z).abs() > 1.000001
    {
        return false;
    }
    controlled_block_impact_at(projectile, &block, &point)
}

unsafe extern "C" fn arrow_stacks(raw: abi::EntityRef, out: abi::Sink) -> bool {
    use pumpkin_core::entity::projectile::arrow::ArrowEntity;
    // SAFETY: the arrow and output sink are borrowed for this call.
    let Some(arrow) = (unsafe { crate::content::entity(raw) })
        .and_then(|base| base.cast_any().downcast_ref::<ArrowEntity>())
    else {
        return false;
    };
    let Some(ammunition) = arrow.get_ammunition_item().to_nbt() else {
        return false;
    };
    let ammunition = Nbt::from(ammunition).write_canonical();
    let weapon = arrow
        .get_weapon_item()
        .and_then(|stack| stack.to_nbt())
        .map(|stack| Nbt::from(stack).write_canonical());
    if ammunition.len() > abi::MAX_STACK_BYTES
        || weapon
            .as_ref()
            .is_some_and(|bytes| bytes.len() > abi::MAX_STACK_BYTES)
    {
        return false;
    }
    // SAFETY: the output copies these temporary byte buffers synchronously.
    unsafe {
        (out.put)(out.ctx, 0, Str::new(&ammunition));
        if let Some(weapon) = weapon {
            (out.put)(out.ctx, 1, Str::new(&weapon));
        }
    }
    true
}

unsafe extern "C" fn arrow_post_hurt(raw: abi::EntityRef, target: abi::EntityRef) -> bool {
    use pumpkin_core::entity::projectile::arrow::ArrowEntity;
    use std::sync::atomic::Ordering;
    // SAFETY: both handles are borrowed for this call.
    let (Some(arrow), Some(target)) = (
        (unsafe { crate::content::entity(raw) })
            .and_then(|base| base.cast_any().downcast_ref::<ArrowEntity>()),
        unsafe { crate::content::entity(target) },
    ) else {
        return false;
    };
    let Some(living) = target.get_living_entity() else {
        return false;
    };
    if arrow
        .entity
        .controlled_projectile_lease
        .load(Ordering::Relaxed)
        <= 0
        || arrow.entity.is_removed()
        || !Arc::ptr_eq(
            &arrow.entity.world.load(),
            &target.get_entity().world.load(),
        )
    {
        return false;
    }
    arrow.do_post_hurt_effects(living, target);
    true
}

pub fn dispense(world: &Arc<World>, position: &BlockPos, facing: Facing, stack: &ItemStack) -> u8 {
    let Some(callback) = crate::content::dispenser_callback(stack.item.id) else {
        return 0;
    };
    let Some(saved) = stack.to_nbt() else {
        return 0;
    };
    let bytes = Nbt::from(saved).write_canonical();
    if bytes.len() > abi::MAX_STACK_BYTES {
        return 0;
    }
    // SAFETY: world and saved stack are borrowed for the synchronous callback.
    unsafe {
        callback(
            ptr::from_ref(world.as_ref()).cast(),
            crate::native::pos(*position),
            facing.to_block_direction() as u8,
            Str::new(&bytes),
        )
    }
}

unsafe extern "C" fn prime_tnt(raw: WorldRef, position: abi::Pos, fuse: u32, igniter: i32) -> bool {
    // SAFETY: world is borrowed for the call.
    let Some(world) = (unsafe { crate::content::world(raw) }).and_then(crate::content::shared)
    else {
        return false;
    };
    let position = crate::content::block_pos(position);
    if !(1..=i16::MAX as u32).contains(&fuse)
        || world.get_block_state_id_if_loaded(&position).is_none()
    {
        return false;
    }
    let owner = world.get_entity_by_id(igniter);
    if igniter != -1 && owner.is_none() {
        return false;
    }
    TNTBlock::prime_by_with_fuse(
        &world,
        &position,
        fuse,
        owner.as_deref().map(EntityBase::get_entity),
    )
}
