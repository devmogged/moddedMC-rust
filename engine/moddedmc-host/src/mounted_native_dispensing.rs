//! Native entity outputs from a real mounted, paid dispenser operation.
use std::sync::Arc;

use moddedmc_api::abi::{self, Str, WorldRef};
use pumpkin_core::{
    block::blocks::redstone::dispenser::DispenserBlock,
    entity::{
        Entity, EntityBase,
        projectile::{
            lingering_potion::LingeringPotionEntity,
            mounted_payload::{DURABLE_MOUNTED_MARKER, is_durable_mounted_record},
            small_fireball::SmallFireballEntity,
            snowball::SnowballEntity,
            splash_potion::SplashPotionEntity,
        },
        tnt::TNTEntity,
    },
    item::items::spawn_egg::{is_registered_spawn_egg, stage_mounted_spawn_egg},
    world::{DURABLE_ENTITY_MARKER, World},
};
use pumpkin_data::{
    BlockDirection,
    dispense_behavior::DEFAULT_PROJECTILE,
    entity::EntityType,
    game_event::GameEvent,
    item::Item,
    item_stack::ItemStack,
    sound::{Sound, SoundCategory},
    world::WorldEvent,
};
use pumpkin_nbt::compound::NbtCompound;
use pumpkin_util::math::{position::BlockPos, vector3::Vector3};

use crate::{
    block_output::commit_archive_drop,
    content::{self, block_pos},
    machine_fireworks::{can_stage_at, mounted_archive},
    menu_checkpoint::{DropPlan, dimension_key},
    stacks::read_exact_stack,
};

pub static TABLE: abi::MountedNativeDispensingV1 = abi::MountedNativeDispensingV1 {
    size: size_of::<abi::MountedNativeDispensingV1>(),
    dispense,
};

pub static WITH_EGGS: abi::MountedNativeDispensingV2 = abi::MountedNativeDispensingV2 {
    v1: abi::MountedNativeDispensingV1 {
        size: size_of::<abi::MountedNativeDispensingV2>(),
        dispense,
    },
    is_spawn_egg,
    spawn_egg,
};

fn carrier_motion(site: &abi::MountedDispenseSite) -> Option<Vector3<f64>> {
    let [x, y, z] = site.carrier_motion.0;
    [x, y, z]
        .into_iter()
        .all(|value| value.is_finite() && value.abs() <= 8.0)
        .then_some(Vector3::new(x, y, z))
}

// Snowball has the ordinary projectile settings, not the potion multiplier.
// Create's mounted wrapper adds the carrier motion before computing the speed.
fn snowball_launch(face: Vector3<f64>, motion: Vector3<f64>) -> (Vector3<f64>, f64) {
    let direction = face * f64::from(DEFAULT_PROJECTILE.power) + motion;
    (direction, f64::from(direction.dot(&direction).sqrt() as f32))
}

fn stage(
    world: &World,
    pos: Vector3<f64>,
    face: Vector3<f64>,
    motion: Vector3<f64>,
    stack: ItemStack,
) -> Option<DropPlan> {
    if stack.item_count != 1 || !can_stage_at(world, pos) {
        return None;
    }
    let shared = content::shared(world)?;
    let base = |kind: &'static EntityType| {
        Entity::from_uuid(uuid::Uuid::new_v4(), shared.clone(), pos, kind)
    };

    // The two released potions share one velocity rule. The carrier contributes
    // both direction and speed to the thrown projectile, not the spawning cell.
    let potion_velocity = || face * f64::from(1.1f32 * 1.25) + motion;
    let entity: Arc<dyn EntityBase> = match stack.item {
        item if item == &Item::SPLASH_POTION => {
            let potion = SplashPotionEntity::new(base(&EntityType::SPLASH_POTION));
            potion.set_item_stack(stack);
            let v = potion_velocity();
            potion
                .thrown
                .set_velocity(v.x, v.y, v.z, f64::from(v.dot(&v).sqrt() as f32), 3.0);
            Arc::new(potion)
        }
        item if item == &Item::LINGERING_POTION => {
            let potion = LingeringPotionEntity::new(base(&EntityType::LINGERING_POTION));
            potion.set_item_stack(stack);
            let v = potion_velocity();
            potion
                .thrown
                .set_velocity(v.x, v.y, v.z, f64::from(v.dot(&v).sqrt() as f32), 3.0);
            Arc::new(potion)
        }
        item if item == &Item::SNOWBALL => {
            let snowball = SnowballEntity::new(base(&EntityType::SNOWBALL));
            if !snowball.set_flight_item(stack) {
                return None;
            }
            let (v, speed) = snowball_launch(face, motion);
            snowball.thrown.set_velocity(
                v.x,
                v.y,
                v.z,
                speed,
                f64::from(DEFAULT_PROJECTILE.uncertainty),
            );
            Arc::new(snowball)
        }
        item if item == &Item::FIRE_CHARGE => {
            let fireball = SmallFireballEntity::new(base(&EntityType::SMALL_FIREBALL));
            fireball.set_item_stack(stack);
            let draw = || world.next_gameplay_gaussian() * 0.05;
            let v = face + motion + Vector3::new(draw(), draw(), draw());
            fireball.thrown.assign_directional_movement(v);
            Arc::new(fireball)
        }
        item if item == &Item::TNT => {
            TNTEntity::primed_at(&shared, pos, TNTEntity::DEFAULT_FUSE, None)
        }
        _ => return None,
    };
    let mut record = NbtCompound::new();
    entity.write_nbt(&mut record);
    record.put_bool(DURABLE_ENTITY_MARKER, true);
    record.put_bool(DURABLE_MOUNTED_MARKER, true);
    is_durable_mounted_record(&record).then_some(DropPlan {
        dimension: dimension_key(world)?,
        record,
    })
}

unsafe extern "C" fn dispense(
    raw: WorldRef,
    site: *const abi::MountedDispenseSite,
    archive: *const abi::OutputArchiveEdit,
    stack: Str,
) -> bool {
    // SAFETY: the SDK borrows the same live world, typed outlet and exact archive.
    let (Some(world), Some(site), Some(archive), Some(stack)) = (
        unsafe { content::world(raw) },
        unsafe { site.as_ref() },
        unsafe { archive.as_ref() },
        read_exact_stack(stack),
    ) else {
        return false;
    };
    let Some(motion) = carrier_motion(site) else {
        return false;
    };
    let Some((direction, archive)) = mounted_archive(raw, site.normal, archive) else {
        return false;
    };
    let activation = block_pos(site.activation);
    let pos = activation.to_centered_f64() + direction * 0.7;
    let projectile = (stack.item != &Item::TNT).then(|| {
        if stack.item == &Item::SNOWBALL {
            &DEFAULT_PROJECTILE
        } else {
            DispenserBlock::shoot_config(&stack)
        }
    });
    let Some(plan) = stage(world, pos, direction, motion, stack) else {
        return false;
    };
    if commit_archive_drop(world, archive, &plan).is_none() {
        return false;
    }
    if let Some(config) = projectile {
        let outlet = activation.to_centered_f64() + direction * 0.5;
        DispenserBlock::play_projectile_sound(world, &outlet, config);
    } else {
        world.play_sound(Sound::EntityTntPrimed, SoundCategory::Blocks, &pos);
        world.sync_world_event(WorldEvent::SoundDispenserDispense, activation, 0);
    }
    shoot_smoke(world, activation, direction);
    true
}

unsafe extern "C" fn is_spawn_egg(item: Str) -> bool {
    if item.ptr.is_null() || item.len == 0 || item.len > 512 {
        return false;
    }
    // SAFETY: the complete registry identifier is borrowed for this call.
    Item::from_registry_key(unsafe { item.str() }).is_some_and(is_registered_spawn_egg)
}

unsafe extern "C" fn spawn_egg(
    raw: WorldRef,
    site: *const abi::MountedDispenseSite,
    archive: *const abi::OutputArchiveEdit,
    stack: Str,
) -> bool {
    // SAFETY: world, typed outlet, and exact stack and archive are borrowed for this call.
    let (Some(world), Some(site), Some(archive), Some(stack)) = (
        unsafe { content::world(raw) },
        unsafe { site.as_ref() },
        unsafe { archive.as_ref() },
        read_exact_stack(stack),
    ) else {
        return false;
    };
    let (Some(motion), Some((direction, archive)), Some(shared), Some(dimension)) = (
        carrier_motion(site),
        mounted_archive(raw, site.normal, archive),
        content::shared(world),
        dimension_key(world),
    ) else {
        return false;
    };
    let activation = block_pos(site.activation);
    let delta = BlockPos::floored_v(direction + Vector3::new(0.7, 0.7, 0.7));
    let target = BlockPos(activation.0 + delta.0);
    if !can_stage_at(world, target.to_centered_f64()) {
        return false;
    }
    let Some(mob) =
        stage_mounted_spawn_egg(&stack, &shared, target, direction.y < 0.5, motion * 2.0)
    else {
        return false;
    };
    let mut record = NbtCompound::new();
    mob.write_nbt(&mut record);
    record.put_bool(DURABLE_ENTITY_MARKER, true);
    let plan = DropPlan { dimension, record };
    if commit_archive_drop(world, archive, &plan).is_none() {
        return false;
    }
    world.emit_game_event(GameEvent::EntityPlace.name(), mob.get_entity().pos.load());
    world.sync_world_event(WorldEvent::SoundDispenserDispense, activation, 0);
    shoot_smoke(world, activation, direction);
    true
}

fn shoot_smoke(world: &World, pos: BlockPos, direction: Vector3<f64>) {
    let mut best = f64::NEG_INFINITY;
    let mut facing = 0;
    for index in 0..6 {
        let Some(face) = BlockDirection::from_index(index) else {
            continue;
        };
        let score = face.to_offset().to_f64().dot(&direction);
        if score > best {
            best = score;
            facing = index;
        }
    }
    world.sync_world_event(WorldEvent::ParticlesShootSmoke, pos, i32::from(facing));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snowball_launch_adds_carrier_motion_before_float_speed() {
        let face = Vector3::new(0.0, 0.0, 1.0);
        let motion = Vector3::new(0.25, -0.1, 0.5);
        let (direction, speed) = snowball_launch(face, motion);
        let expected = Vector3::new(0.25, -0.1, 0.5 + f64::from(1.1f32));
        assert_eq!(direction, expected);
        assert_eq!(speed, f64::from(expected.dot(&expected).sqrt() as f32));
        assert_eq!(DEFAULT_PROJECTILE.uncertainty, 6.0);

        let (cancelled, speed) =
            snowball_launch(face, Vector3::new(0.0, 0.0, -f64::from(1.1f32)));
        assert_eq!(cancelled, Vector3::default());
        assert_eq!(speed, 0.0);
    }
}
