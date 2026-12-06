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
    firework_payload,
    clear_piercing,
};

unsafe extern "C" fn clear_piercing(raw: abi::EntityRef) -> bool {
    use pumpkin_core::entity::projectile::{arrow::ArrowEntity, trident::TridentEntity};

    // SAFETY: the projectile is borrowed for this synchronous call.
    let Some(projectile) = (unsafe { crate::content::entity(raw) }) else {
        return false;
    };
    if let Some(arrow) = projectile.cast_any().downcast_ref::<ArrowEntity>() {
        arrow.set_pierce_level(0);
    } else if let Some(trident) = projectile.cast_any().downcast_ref::<TridentEntity>() {
        trident.set_pierce_level(0);
    } else {
        return false;
    }
    true
}

unsafe extern "C" fn firework_payload(
    raw: WorldRef,
    source: i32,
    owner: i32,
    attached: i32,
    stack: Str,
) -> bool {
    use pumpkin_core::entity::projectile::firework_rocket::deal_firework_damage;
    use pumpkin_data::data_component_impl::FireworksImpl;

    // SAFETY: the world and stack are borrowed for the call.
    let (Some(world), Some(stack)) = (
        unsafe { crate::content::world(raw) },
        crate::stacks::read_stack(stack),
    ) else {
        return false;
    };
    let (Some(source), Some(fireworks)) = (
        world.get_entity_by_id(source),
        stack.get_data_component::<FireworksImpl>(),
    ) else {
        return false;
    };
    if !(1..=256).contains(&fireworks.explosions.len()) {
        return false;
    }
    let owner = world.get_entity_by_id(owner);
    deal_firework_damage(
        world,
        source.as_ref(),
        owner.as_deref(),
        (attached >= 0).then_some(attached),
        fireworks.explosions.len(),
    );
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
