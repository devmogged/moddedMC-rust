//! Native entity outputs from a real mounted, paid dispenser operation.
use std::sync::Arc;

use moddedmc_api::abi::{self, Str, WorldRef};
use pumpkin_core::{
    entity::{
        Entity, EntityBase,
        projectile::{
            lingering_potion::LingeringPotionEntity,
            mounted_payload::{DURABLE_MOUNTED_MARKER, is_durable_mounted_record},
            small_fireball::SmallFireballEntity,
            splash_potion::SplashPotionEntity,
        },
        tnt::TNTEntity,
    },
    world::{DURABLE_ENTITY_MARKER, World},
};
use pumpkin_data::{
    BlockDirection,
    entity::EntityType,
    item::Item,
    item_stack::ItemStack,
    sound::{Sound, SoundCategory},
    world::WorldEvent,
};
use pumpkin_nbt::compound::NbtCompound;
use pumpkin_util::math::vector3::Vector3;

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
    if site
        .carrier_motion
        .0
        .iter()
        .any(|value| value.abs() > 8.0 || !value.is_finite())
    {
        return false;
    }
    let Some((direction, archive)) = mounted_archive(raw, site.normal, archive) else {
        return false;
    };
    let [x, y, z] = site.carrier_motion.0;
    let pos = block_pos(site.activation).to_centered_f64() + direction * 0.7;
    let Some(plan) = stage(world, pos, direction, Vector3::new(x, y, z), stack) else {
        return false;
    };
    if commit_archive_drop(world, archive, &plan).is_none() {
        return false;
    }
    let event = match plan.record.get_string("id") {
        Some("minecraft:small_fireball") => WorldEvent::SoundBlazeFireball,
        Some("minecraft:tnt") => {
            world.play_sound(Sound::EntityTntPrimed, SoundCategory::Blocks, &pos);
            WorldEvent::SoundDispenserDispense
        }
        _ => WorldEvent::SoundDispenserProjectileLaunch,
    };
    let pos = block_pos(site.activation);
    world.sync_world_event(event, pos, 0);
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
    true
}
