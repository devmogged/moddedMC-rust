//! Stage native projectiles without admitting them to the world.
use crate::{
    content,
    menu_checkpoint::{DropPlan, dimension_key, transfer::Edit},
    player_transactions::{LaunchHandEdit, launch_from_player_hand, publication},
    saved_data,
};
use moddedmc_api::abi::{self, ControlledProjectileSpawn, EntityRef, StackRef, Str, WorldRef};
use pumpkin_core::{
    entity::{EntityBase, r#type::from_type},
    plugin::api::events::entity::entity_spawn::EntitySpawnEvent,
    world::{
        DURABLE_ENTITY_MARKER, World, is_durable_controlled_projectile,
        is_durable_native_projectile, journaled_projectile_type,
    },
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

pub static VANILLA_LAUNCH: abi::JournaledProjectileLaunchV2 = abi::JournaledProjectileLaunchV2 {
    v1: abi::JournaledProjectileLaunchV1 {
        size: size_of::<abi::JournaledProjectileLaunchV2>(),
        compare_hand,
    },
    consume_hand,
};

pub static ITEM_LAUNCH: abi::JournaledProjectileLaunchV3 = abi::JournaledProjectileLaunchV3 {
    v2: abi::JournaledProjectileLaunchV2 {
        v1: abi::JournaledProjectileLaunchV1 {
            size: size_of::<abi::JournaledProjectileLaunchV3>(),
            compare_hand,
        },
        consume_hand,
    },
    consume_hand_with_display,
};

unsafe extern "C" fn consume_hand(
    raw: WorldRef,
    player: EntityRef,
    stack: StackRef,
    expected: Str,
    count: u8,
    shot: *const abi::VanillaProjectileSpawn,
) -> bool {
    // SAFETY: the caller borrows live handles and all payload bytes for this call.
    unsafe { consume_native_hand(raw, player, stack, expected, count, shot, false) }
}

unsafe extern "C" fn consume_hand_with_display(
    raw: WorldRef,
    player: EntityRef,
    stack: StackRef,
    expected: Str,
    count: u8,
    shot: *const abi::VanillaProjectileSpawn,
) -> bool {
    // SAFETY: the caller borrows live handles and all payload bytes for this call.
    unsafe { consume_native_hand(raw, player, stack, expected, count, shot, true) }
}

unsafe fn consume_native_hand(
    raw: WorldRef,
    player: EntityRef,
    stack: StackRef,
    expected: Str,
    count: u8,
    shot: *const abi::VanillaProjectileSpawn,
    show_hand: bool,
) -> bool {
    use pumpkin_core::entity::projectile::snowball::SnowballEntity;

    // SAFETY: the ABI descriptor is borrowed throughout settlement.
    let Some(shot) = (unsafe { shot.as_ref() }) else {
        return false;
    };
    if shot.kind.ptr.is_null()
        || !(1..=64).contains(&shot.kind.len)
        || (shot.data_key.len != 0 && shot.data_key.ptr.is_null())
        || (shot.data.len != 0 && shot.data.ptr.is_null())
        || (shot.data_key.len == 0) != (shot.data.len == 0)
    {
        return false;
    }
    // SAFETY: the SDK supplies a borrowed kind and live handles for the call.
    let Ok(kind) = std::str::from_utf8(unsafe { shot.kind.bytes() }) else {
        return false;
    };
    let Some(kind) = journaled_projectile_type(kind) else {
        return false;
    };
    let Some((position, velocity)) = geometry(shot.position, shot.velocity) else {
        return false;
    };
    let flight_item = if show_hand {
        if kind.id != EntityType::SNOWBALL.id {
            return false;
        }
        let Some(item) = crate::stacks::read_exact_stack(expected) else {
            return false;
        };
        Some(item)
    } else {
        None
    };
    // SAFETY: all handles, the hand preimage and the shot remain borrowed.
    unsafe {
        launch(
            raw,
            player,
            stack,
            expected,
            LaunchHandEdit::Consume(count),
            |world, dimension, owner| {
                if !loaded(world, position) {
                    return None;
                }
                let projectile = from_type(kind, position, world, Uuid::new_v4());
                if let Some(item) = flight_item
                    && !projectile
                        .cast_any()
                        .downcast_ref::<SnowballEntity>()?
                        .set_flight_item(item)
                {
                    return None;
                }
                projectile.get_projectile_owner()?.set_uuid(Some(owner));
                let base = projectile.get_entity();
                base.set_velocity(velocity);
                base.set_rotation(
                    velocity.x.atan2(velocity.z).to_degrees() as f32,
                    velocity.y.atan2(velocity.x.hypot(velocity.z)).to_degrees() as f32,
                );
                if shot.data_key.len != 0
                    && !crate::entities::store_data(base, shot.data_key, shot.data)
                {
                    return None;
                }
                let mut record = NbtCompound::new();
                projectile.write_nbt(&mut record);
                record.put_bool(DURABLE_ENTITY_MARKER, true);
                if !is_durable_native_projectile(&record) || record.get_uuid("Owner") != Some(owner)
                {
                    return None;
                }
                Some(vec![publication(&DropPlan {
                    dimension: dimension.to_owned(),
                    record,
                })?])
            },
        )
    }
}

fn geometry(position: abi::Vec3, velocity: abi::Vec3) -> Option<(Vector3<f64>, Vector3<f64>)> {
    let [x, y, z] = position.0;
    let [vx, vy, vz] = velocity.0;
    (x.abs() <= 30_000_000.0
        && y.abs() <= 20_000_000.0
        && z.abs() <= 30_000_000.0
        && [vx, vy, vz].iter().all(|axis| axis.is_finite()))
    .then(|| (Vector3::new(x, y, z), Vector3::new(vx, vy, vz)))
}

fn loaded(world: &World, position: Vector3<f64>) -> bool {
    let block = BlockPos::floored_v(position);
    world.is_in_build_limit(block) && world.get_block_state_id_if_loaded(&block).is_some()
}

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
            LaunchHandEdit::Replace(replacement),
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
    change: LaunchHandEdit,
    plan: impl FnOnce(&Arc<World>, &str, Uuid) -> Option<Vec<Edit>>,
) -> bool {
    if expected.ptr.is_null()
        || matches!(change, LaunchHandEdit::Replace(replacement) if replacement.len != 0 && replacement.ptr.is_null())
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
    launch_from_player_hand(&world, player, stack, expected, change, || {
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
    let (position, velocity) = geometry(shot.position, shot.velocity)?;
    if !loaded(world, position) {
        return None;
    }
    let projectile = from_type(kind, position, world, id);
    projectile.get_projectile_owner()?.set_uuid(owner);
    let base = projectile.get_entity();
    base.set_velocity(velocity);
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
