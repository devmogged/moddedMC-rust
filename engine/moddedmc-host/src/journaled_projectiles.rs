//! Stage lease-controlled native entities without admitting them to the world.
use crate::{
    content,
    menu_checkpoint::{DropPlan, dimension_key, transfer::Edit},
    player_transactions::{launch_from_player_hand, publication},
    saved_data,
};
use moddedmc_api::abi::{self, ControlledProjectileSpawn, EntityRef, StackRef, Str, WorldRef};
use pumpkin_core::{
    entity::{EntityBase, r#type::from_type},
    plugin::api::events::entity::entity_spawn::EntitySpawnEvent,
    world::{DURABLE_ENTITY_MARKER, World, is_durable_controlled_projectile},
};
use pumpkin_data::entity::EntityType;
use pumpkin_nbt::compound::NbtCompound;
use pumpkin_util::math::{position::BlockPos, vector3::Vector3};
use std::sync::{Arc, atomic::Ordering};
use uuid::Uuid;

pub const LAUNCH_BATCH_TAG: &str = "PumpkinControlledLaunchBatch";
pub const LAUNCH_ORDER_TAG: &str = "PumpkinControlledLaunchOrder";

pub static JOURNALED_LAUNCH: abi::JournaledProjectileLaunchV1 = abi::JournaledProjectileLaunchV1 {
    size: size_of::<abi::JournaledProjectileLaunchV1>(),
    compare_hand,
};

unsafe extern "C" fn compare_hand(
    raw: WorldRef,
    player: EntityRef,
    stack: StackRef,
    expected: Str,
    replacement: Str,
    shots: *const ControlledProjectileSpawn,
    count: usize,
) -> bool {
    if shots.is_null() || !(1..=abi::MAX_BLOCK_BREAK_DROPS).contains(&count) {
        return false;
    }
    // SAFETY: the caller provides count initialized descriptors for this call.
    let shots = unsafe { std::slice::from_raw_parts(shots, count) };
    // SAFETY: the remaining handles and images are borrowed throughout settlement.
    unsafe {
        launch(
            raw,
            player,
            stack,
            expected,
            replacement,
            |world, dimension, owner| {
                shots
                    .iter()
                    .map(|shot| {
                        let projectile = make_projectile(world, Some(owner), shot)?;
                        publication_edit(dimension, projectile.as_ref(), None)
                    })
                    .collect()
            },
        )
    }
}

pub unsafe fn launch(
    raw: WorldRef,
    player: EntityRef,
    stack: StackRef,
    expected: Str,
    replacement: Str,
    plan: impl FnOnce(&Arc<World>, &str, Uuid) -> Option<Vec<Edit>>,
) -> bool {
    if expected.ptr.is_null()
        || (replacement.len != 0 && replacement.ptr.is_null())
        || saved_data::external_checkpoint().is_some()
    {
        return false;
    }
    // SAFETY: the world and player handles are borrowed from the active callback.
    let (Some(world), Some(player)) = (
        unsafe { content::world(raw) }.and_then(content::shared),
        unsafe { content::entity(player) }.and_then(EntityBase::get_player),
    ) else {
        return false;
    };
    let Some(server) = world.server.upgrade() else {
        return false;
    };
    if server.plugin_manager.has_handlers::<EntitySpawnEvent>() {
        return false;
    }
    let Some(dimension) = dimension_key(&world) else {
        return false;
    };
    launch_from_player_hand(&world, player, stack, expected, replacement, || {
        plan(&world, &dimension, player.get_entity().entity_uuid)
    })
}

pub fn make_projectile(
    world: &Arc<World>,
    owner: Option<Uuid>,
    shot: &ControlledProjectileSpawn,
) -> Option<Arc<dyn EntityBase>> {
    let id = Uuid::from_bytes(shot.uuid);
    if id.is_nil() || shot.kind.len == 0 || shot.kind.len > 32 || shot.kind.ptr.is_null() {
        return None;
    }
    // SAFETY: the bounded kind string belongs to this launch descriptor.
    let kind = match unsafe { shot.kind.str() } {
        "arrow" | "minecraft:arrow" => &EntityType::ARROW,
        "snowball" | "minecraft:snowball" => &EntityType::SNOWBALL,
        "fireball" | "minecraft:fireball" => &EntityType::FIREBALL,
        _ => return None,
    };
    let [x, y, z] = shot.position.0;
    if !(x.abs() <= 30_000_000.0 && y.abs() <= 20_000_000.0 && z.abs() <= 30_000_000.0) {
        return None;
    }
    let position = Vector3::new(x, y, z);
    let block = BlockPos::floored_v(position);
    if !world.is_in_build_limit(block) || world.get_block_state_id_if_loaded(&block).is_none() {
        return None;
    }
    let [x, y, z] = shot.velocity.0;
    if ![x, y, z].iter().all(|axis| axis.is_finite()) {
        return None;
    }
    let projectile = from_type(kind, position, world, id);
    projectile.get_projectile_owner()?.set_uuid(owner);
    let base = projectile.get_entity();
    base.set_velocity(Vector3::new(x, y, z));
    base.controlled_projectile_lease.store(3, Ordering::Relaxed);
    base.set_has_no_gravity(true);
    Some(projectile)
}

pub fn publication_edit(
    dimension: &str,
    projectile: &dyn EntityBase,
    batch: Option<(Uuid, i32)>,
) -> Option<Edit> {
    let mut record = NbtCompound::new();
    projectile.write_nbt(&mut record);
    record.put_bool(DURABLE_ENTITY_MARKER, true);
    if let Some((batch, order)) = batch {
        record.put_uuid(LAUNCH_BATCH_TAG, batch);
        record.put_int(LAUNCH_ORDER_TAG, order);
    }
    if !is_durable_controlled_projectile(&record) {
        return None;
    }
    publication(&DropPlan {
        dimension: dimension.to_owned(),
        record,
    })
}
