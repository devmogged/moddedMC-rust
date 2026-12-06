use std::{ptr, sync::Arc};

use moddedmc_api::abi::{self, Str, WorldRef};
use pumpkin_core::{block::blocks::tnt::TNTBlock, entity::EntityBase, world::World};
use pumpkin_data::{FacingExt, block_properties::Facing, item_stack::ItemStack};
use pumpkin_nbt::Nbt;
use pumpkin_util::math::position::BlockPos;

pub static DISPENSE_MOBS: abi::DispenseMobsV1 = abi::DispenseMobsV1 {
    size: size_of::<abi::DispenseMobsV1>(),
    register: crate::content::register_dispense_mob,
};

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

type MobPlan = Result<Option<(String, Vec<u8>, abi::Vec3)>, ()>;

unsafe extern "C" fn collect_mob_plan(
    context: *mut std::ffi::c_void,
    kind: Str,
    saved: Str,
    at: abi::Vec3,
) -> bool {
    // SAFETY: this sink points to the single plan borrowed from dispense_mob.
    let plan = unsafe { &mut *context.cast::<MobPlan>() };
    if !matches!(plan, Ok(None))
        || !(1..=256).contains(&kind.len)
        || !(1..=abi::MAX_STACK_BYTES).contains(&saved.len)
        || kind.ptr.is_null()
        || saved.ptr.is_null()
    {
        *plan = Err(());
        return false;
    }
    // SAFETY: bounded strings and data are borrowed for the call.
    let (kind, saved) = unsafe { (kind.str(), saved.bytes()) };
    if kind.is_empty() {
        *plan = Err(());
        return false;
    }
    *plan = Ok(Some((kind.to_owned(), saved.to_vec(), at)));
    true
}

pub fn dispense_mob(
    world: &Arc<World>,
    position: &BlockPos,
    facing: Facing,
    slot: usize,
    stack: &ItemStack,
) -> bool {
    let (Some(callback), Some(saved)) = (
        crate::content::dispenser_mob_callback(stack.item.id),
        stack.to_nbt(),
    ) else {
        return false;
    };
    let bytes = Nbt::from(saved).write_canonical();
    if bytes.len() > abi::MAX_STACK_BYTES {
        return false;
    }
    let mut plan: MobPlan = Ok(None);
    // SAFETY: all handles, bytes and the output context are borrowed synchronously.
    let accepted = unsafe {
        callback(
            Arc::as_ptr(world).cast(),
            crate::native::pos(*position),
            facing.to_block_direction() as u8,
            Str::new(&bytes),
            ptr::from_mut(&mut plan).cast(),
            collect_mob_plan,
        )
    };
    if !accepted {
        return false;
    }
    let Ok(Some((kind, saved, at))) = plan else {
        return false;
    };
    crate::mobs::restore_from_dispenser(world, *position, slot, stack, &kind, &saved, at.0)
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
