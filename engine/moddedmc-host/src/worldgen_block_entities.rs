//! Validate block-entity data passed into generation and live spawner edits.

use std::ffi::c_void;

use moddedmc_api::abi::{self, Pos, Sink, Str, WorldRef};
use pumpkin_core::{block::entities::mob_spawner::MobSpawnerBlockEntity, world::World};
use pumpkin_data::entity::EntityType;
use pumpkin_nbt::{Nbt, deserializer::NbtReadHelperJava};
use pumpkin_util::math::vector3::Vector3;
use pumpkin_world::generation::native_features::Region;

const MAX_PAYLOAD_BYTES: usize = 64 * 1024;

pub static TABLE: abi::WorldgenBlockEntitiesV1 = abi::WorldgenBlockEntitiesV1 {
    size: size_of::<abi::WorldgenBlockEntitiesV1>(),
    replace_generated,
    spawner_target,
    replace_spawner_target,
};

unsafe extern "C" fn replace_generated(
    raw: *mut c_void,
    pos: Pos,
    expected: u32,
    state: u32,
    payload: Str,
) -> bool {
    if payload.len == 0 || payload.len > MAX_PAYLOAD_BYTES {
        return false;
    }
    // SAFETY: the host lends an exclusive region to the synchronous generation callback.
    let Some(region) = (unsafe { raw.cast::<Region<'_>>().as_mut() }) else {
        return false;
    };
    // SAFETY: the payload is borrowed, and its size has been checked.
    let mut bytes = unsafe { payload.bytes() };
    let Ok(nbt) = Nbt::read(&mut NbtReadHelperJava::new(&mut bytes)) else {
        return false;
    };
    bytes.is_empty()
        && region.replace_with_block_entity(Vector3::new(pos.x, pos.y, pos.z), expected, state, nbt.root_tag)
}

unsafe extern "C" fn spawner_target(raw: WorldRef, pos: Pos, out: Sink) -> bool {
    // SAFETY: the world is borrowed during this call.
    let Some(world) = (unsafe { raw.cast::<World>().as_ref() }) else {
        return false;
    };
    let Some(entity) = world.get_block_entity(&crate::content::block_pos(pos)) else {
        return false;
    };
    let Some(target) = entity
        .as_any()
        .downcast_ref::<MobSpawnerBlockEntity>()
        .and_then(MobSpawnerBlockEntity::target_id)
    else {
        return false;
    };
    // SAFETY: the sink copies the borrowed ID before returning.
    unsafe { (out.put)(out.ctx, 0, Str::from(target.as_str())) };
    true
}

unsafe extern "C" fn replace_spawner_target(raw: WorldRef, pos: Pos, expected: Str, next: Str) -> bool {
    // SAFETY: the world and IDs are borrowed during this call.
    let Some(world) = (unsafe { raw.cast::<World>().as_ref() }).and_then(crate::content::shared) else {
        return false;
    };
    let (expected, next) = unsafe { (expected.str(), next.str()) };
    let replacement = crate::mobs::target_carrier(next)
        .map(|(id, carrier)| (carrier, Some(id)))
        .or_else(|| EntityType::from_name(next.strip_prefix("minecraft:").unwrap_or(next)).map(|kind| (kind, None)));
    let Some((kind, native_id)) = replacement else {
        return false;
    };
    let Some(entity) = world.get_block_entity(&crate::content::block_pos(pos)) else {
        return false;
    };
    if !entity
        .as_any()
        .downcast_ref::<MobSpawnerBlockEntity>()
        .is_some_and(|spawner| spawner.compare_spawn_target(expected, kind, native_id))
    {
        return false;
    }
    world.update_block_entity(&entity);
    true
}
