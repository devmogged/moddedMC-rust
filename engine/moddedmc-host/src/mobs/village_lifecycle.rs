use std::sync::PoisonError;

use moddedmc_api::abi::{EntityRef, Pos, villager_poi_kind};
use pumpkin_core::entity::{
    EntityBase, ai::brain::memory::types, mob::Mob, passive::villager::VillagerEntity,
};
use pumpkin_data::environment_attribute::Activity;

use crate::content::entity;

fn native_villager(base: &dyn EntityBase) -> Option<&VillagerEntity> {
    if !base.get_entity().is_alive() || super::registered_kind(base).is_some() {
        return None;
    }
    base.cast_any().downcast_ref()
}

pub(super) unsafe extern "C" fn villager_poi(raw: EntityRef, kind: u8, out: *mut Pos) -> bool {
    let memory = match kind {
        villager_poi_kind::HOME => types::HOME,
        villager_poi_kind::JOB_SITE => types::JOB_SITE,
        villager_poi_kind::MEETING_POINT => types::MEETING_POINT,
        _ => return false,
    };
    // SAFETY: the host provides the borrowed entity and the SDK passes a writable output.
    let (Some(villager), Some(out)) = (unsafe { entity(raw) }.and_then(native_villager), unsafe {
        out.as_mut()
    }) else {
        return false;
    };
    let world = villager.get_entity().world.load();
    let position = villager
        .get_mob_entity()
        .with_brain(villager, |brain| brain.get(memory).copied());
    let Some(position) = position.filter(|position| position.dimension.id == world.dimension.id)
    else {
        return false;
    };
    let pos = position.pos.0;
    *out = Pos {
        x: pos.x,
        y: pos.y,
        z: pos.z,
    };
    true
}

pub(super) unsafe extern "C" fn set_villager_alarm(raw: EntityRef, alarm: bool) -> bool {
    // SAFETY: the host provides the borrowed entity for this call.
    let Some(villager) = (unsafe { entity(raw) }).and_then(native_villager) else {
        return false;
    };
    let world = villager.get_entity().world.load();
    let time = world
        .level_time
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .world_age;
    villager.get_mob_entity().with_brain(villager, |brain| {
        if alarm {
            brain.set_active_activity_if_possible(Activity::Hide);
            brain.set(types::IS_PANICKING, true);
            brain.set(types::HEARD_BELL_TIME, time);
        } else {
            brain.set_active_activity_if_possible(Activity::Meet);
            brain.erase(types::IS_PANICKING.id());
            brain.erase(types::HEARD_BELL_TIME.id());
            brain.erase(types::HIDING_PLACE.id());
        }
    });
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use pumpkin_config::world::LevelConfig;
    use pumpkin_core::{block::registry::default_registry, entity::Entity, world::World};
    use pumpkin_data::{dimension::Dimension, entity::EntityType};
    use pumpkin_util::{
        math::{position::BlockPos, vector2::Vector2, vector3::Vector3},
        world_seed::Seed,
    };
    use pumpkin_world::{chunk::ChunkData, level::Level, world_info::LevelData};
    use std::{
        path::PathBuf,
        ptr,
        sync::{Arc, Weak},
    };

    fn test_world(dimension: Dimension) -> (Arc<World>, PathBuf) {
        let root =
            std::env::temp_dir().join(format!("mmc-village-lifecycle-{}", uuid::Uuid::new_v4()));
        let world = World::load(
            Level::from_root_folder(&LevelConfig::default(), root.clone(), 0, dimension.clone()),
            Arc::new(Arc::new(LevelData::default(Seed(0))).into()),
            dimension,
            default_registry(),
            Weak::new(),
        );
        world
            .level
            .loaded_chunks
            .insert(Vector2::new(0, 0), ChunkData::empty_sync(0, 0));
        (world, root)
    }

    #[tokio::test]
    async fn raid_environment_uses_the_native_dimension_permission() -> std::io::Result<()> {
        use crate::mobs::raid_environment_allows_start;

        let pos = Pos { x: 8, y: 64, z: 8 };
        for (dimension, expected) in [(Dimension::OVERWORLD, 1), (Dimension::THE_NETHER, 0)] {
            let (world, root) = test_world(dimension);
            let raw = ptr::from_ref(world.as_ref()).cast();
            // SAFETY: the world remains live while this closure is used.
            let allowed = |pos| unsafe { raid_environment_allows_start(raw, pos) };
            assert_eq!(allowed(pos), expected);
            assert_eq!(allowed(Pos { x: 80, ..pos }), -1);
            world.level.shutdown().await;
            drop(world);
            std::fs::remove_dir_all(root)?;
        }
        Ok(())
    }

    #[tokio::test]
    async fn native_bed_sleep_excludes_other_mobs_until_waking() -> std::io::Result<()> {
        use crate::mobs::{mob_sleeping, start_bed_sleep, stop_bed_sleep};
        use pumpkin_core::entity::r#type::from_type;
        use pumpkin_data::{
            Block,
            block_properties::{BedPart, WhiteBedLikeProperties},
        };
        use pumpkin_world::world::BlockFlags;

        let (world, root) = test_world(Dimension::OVERWORLD);
        let bed = Pos { x: 8, y: 64, z: 8 };
        let head = crate::content::block_pos(bed);
        let mut state = WhiteBedLikeProperties::from_state_id(Block::WHITE_BED.default_state.id);
        let foot = head.offset(state.facing.opposite().to_offset());
        for (pos, part) in [(head, BedPart::Head), (foot, BedPart::Foot)] {
            state.part = part;
            world.set_block_state(
                &pos.down(),
                Block::STONE.default_state.id,
                BlockFlags::empty(),
            );
            world.set_block_state(
                &pos,
                state.to_state_id(&Block::WHITE_BED),
                BlockFlags::empty(),
            );
        }
        let occupied = |pos| {
            let state = world.get_block_state_id_if_loaded(&pos);
            state.is_some_and(|state| WhiteBedLikeProperties::from_state_id(state).occupied)
        };
        let spawn = Vector3::new(8.5, 64.0, 8.5);
        let first = from_type(&EntityType::PIG, spawn, &world, uuid::Uuid::new_v4());
        let second = from_type(&EntityType::PIG, spawn, &world, uuid::Uuid::new_v4());
        let (first, second) = (first.as_ref(), second.as_ref());
        let (first, second) = (ptr::from_ref(&first).cast(), ptr::from_ref(&second).cast());
        world
            .level_time
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .time_of_day = 13_000;

        // SAFETY: both entity handles live through all the calls below.
        let start = |mob| unsafe { start_bed_sleep(mob, bed) };
        // SAFETY: both entity handles live through all the calls below.
        let sleeping = |mob| unsafe { mob_sleeping(mob) };
        // SAFETY: both entity handles live through all the calls below.
        let stop = |mob| unsafe { stop_bed_sleep(mob) };

        assert!(start(first));
        assert_eq!(sleeping(first), 1);
        assert!(occupied(head) && occupied(foot));
        assert!(!start(second));
        assert_eq!(sleeping(second), 0);
        assert!(stop(first));
        assert!(!occupied(head) && !occupied(foot));
        assert!(start(second));
        assert!(stop(second));

        world.level.shutdown().await;
        drop(world);
        std::fs::remove_dir_all(root)
    }

    #[tokio::test]
    async fn village_proximity_counts_only_occupied_pois() -> std::io::Result<()> {
        use crate::mobs::close_to_village;
        use pumpkin_data::poi_type::PoiType;

        let (world, root) = test_world(Dimension::OVERWORLD);
        let center = Pos { x: 8, y: 64, z: 8 };
        let raw = ptr::from_ref(world.as_ref()).cast();
        // SAFETY: the world remains live while this closure is used.
        let near = |pos, sections| unsafe { close_to_village(raw, pos, sections) };
        assert_eq!(near(center, 2), 0);
        assert_eq!(near(Pos { x: 100, ..center }, 2), -1);
        assert_eq!(near(center, u32::MAX), -1);

        let home = BlockPos::new(6, 64, 7);
        assert!(
            world
                .portal_poi
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .add_poi(home, PoiType::Home)
        );
        assert_eq!(near(center, 2), 0);
        assert!(
            world
                .portal_poi
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .acquire_ticket(&home)
        );
        assert_eq!(near(center, 0), 1);

        world.level.shutdown().await;
        drop(world);
        std::fs::remove_dir_all(root)
    }

    #[tokio::test]
    async fn patrol_leadership_and_raid_assignment_use_native_state() -> std::io::Result<()> {
        use crate::mobs::{MOBS, raid_member, raid_wave_leader};
        use pumpkin_core::{
            entity::{mob::raider::create_ominous_banner, r#type::from_type},
            world::raid::Raid,
        };
        use pumpkin_data::{data_component_impl::EquipmentSlot, item::Item, item_stack::ItemStack};
        use pumpkin_util::difficulty::Difficulty;

        let (world, root) = test_world(Dimension::OVERWORLD);
        let spawn = Vector3::new(8.5, 64.0, 8.5);
        let base = from_type(&EntityType::PILLAGER, spawn, &world, uuid::Uuid::new_v4());
        let entity = base.as_ref();
        let raw = ptr::from_ref(&entity).cast();
        let raider = entity
            .get_mob()
            .and_then(|mob| mob.as_raider())
            .ok_or_else(|| std::io::Error::other("pillager has no raider data"))?;
        let center = Pos { x: 8, y: 64, z: 8 };
        let target = Pos { x: 100, ..center };
        let raw_world = ptr::from_ref(world.as_ref()).cast();

        // SAFETY: the entity remains live while this closure is used.
        let configure = |target, leader, eligible| unsafe {
            (MOBS.configure_raider_patrol)(raw, target, leader, eligible)
        };
        // SAFETY: the entity remains live while this closure is used.
        let configure_state = |target, leader, eligible| unsafe {
            (MOBS.configure_raider_patrol_state)(raw, target, leader, eligible)
        };
        // SAFETY: both handles remain live while this closure is used.
        let is_member = || unsafe { raid_member(raw_world, raw) };
        // SAFETY: the entity remains live while this closure is used.
        let is_leader = || unsafe { raid_wave_leader(raw) };

        let invalid_target = Pos {
            x: i32::MIN,
            ..center
        };
        assert!(!configure(invalid_target, true, true));
        assert!(!configure_state(invalid_target, true, true));
        assert!(!raider.is_patrolling());

        let equipment = &raider.get_mob_entity().living_entity.entity_equipment;
        let helmet = ItemStack::new(1, &Item::IRON_HELMET);
        let weapon = ItemStack::new(1, &Item::CROSSBOW);
        drop({
            let mut equipment_guard = equipment.lock().unwrap_or_else(PoisonError::into_inner);
            equipment_guard.put(&EquipmentSlot::HEAD, helmet.clone());
            equipment_guard.put(&EquipmentSlot::MAIN_HAND, weapon.clone())
        });
        assert!(!raider.is_patrol_leader());
        assert!(configure_state(target, true, true));
        assert!(!configure_state(center, false, false));
        assert!(!is_leader());
        assert!(raider.is_patrol_leader() && raider.is_patrolling() && raider.can_join_raid());
        assert_eq!(raider.get_patrol_target(), Some(BlockPos::new(100, 64, 8)));
        let equipped = |slot: &EquipmentSlot| {
            equipment
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .get(slot)
        };
        assert!(equipped(&EquipmentSlot::HEAD).are_equal(&helmet));
        assert!(equipped(&EquipmentSlot::MAIN_HAND).are_equal(&weapon));

        assert!(configure(target, true, true));
        assert!(equipped(&EquipmentSlot::HEAD).are_equal(&create_ominous_banner()));
        assert!(equipped(&EquipmentSlot::MAIN_HAND).are_equal(&weapon));

        let uuid = entity.get_entity().entity_uuid;
        let mut raid = Raid::new(1, BlockPos::new(8, 64, 8), Difficulty::Normal);
        raid.join_raid(1, base.as_ref());
        assert_eq!(raider.get_raider_data().raid_id.load(), Some(1));
        assert_eq!(raider.get_wave(), 1);
        raid.group_to_leader_map.insert(1, uuid);
        world.spawn_entity_non_save(base.clone());
        world
            .raids
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .raid_map
            .insert(1, raid);

        assert!(is_member());
        assert!(is_leader());
        assert!(!configure(center, false, false));
        assert!(!configure_state(center, true, false));
        if let Some(raid) = world
            .raids
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get_mut(1)
        {
            raid.stop(&world);
        }
        assert_eq!(raider.get_raider_data().raid_id.load(), None);
        assert!(!is_member());
        assert!(!is_leader());

        drop(base);
        world.level.shutdown().await;
        drop(world);
        std::fs::remove_dir_all(root)
    }

    #[tokio::test]
    async fn raid_queries_exclude_zero_health_raiders() -> std::io::Result<()> {
        use crate::mobs::{raid_member, raid_wave_leader};
        use pumpkin_core::{entity::r#type::from_type, world::raid::Raid};
        use pumpkin_util::difficulty::Difficulty;

        let (world, root) = test_world(Dimension::OVERWORLD);
        let center = BlockPos::new(8, 64, 8);
        let uuid = uuid::Uuid::new_v4();
        let base = from_type(&EntityType::PILLAGER, center.to_f64(), &world, uuid);
        let mut raid = Raid::new(1, center, Difficulty::Normal);
        raid.join_raid(1, base.as_ref());
        raid.group_to_leader_map.insert(1, uuid);
        world.spawn_entity_non_save(base.clone());

        let entity = base.as_ref();
        let living = entity
            .get_living_entity()
            .ok_or_else(|| std::io::Error::other("missing living raider"))?;
        let raw = ptr::from_ref(&entity).cast();
        let raw_world = ptr::from_ref(world.as_ref()).cast();
        // SAFETY: both handles stay live for each synchronous query.
        let is_member = || unsafe { raid_member(raw_world, raw) };
        // SAFETY: the entity stays live for each synchronous query.
        let is_leader = || unsafe { raid_wave_leader(raw) };
        world
            .raids
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .raid_map
            .insert(1, raid);
        assert!(is_member());
        assert!(is_leader());

        living.health.store(0.0);
        assert!(entity.get_entity().is_alive());
        assert!(!is_member());
        assert!(!is_leader());

        drop(base);
        world.level.shutdown().await;
        drop(world);
        std::fs::remove_dir_all(root)
    }

    #[tokio::test]
    async fn villager_poi_and_alarm_use_the_live_brain() -> std::io::Result<()> {
        use pumpkin_core::entity::ai::brain::memory::GlobalPos;

        let (world, root) = test_world(Dimension::OVERWORLD);
        let villager = VillagerEntity::new(Entity::new(
            world.clone(),
            Vector3::new(8.5, 64.0, 8.5),
            &EntityType::VILLAGER,
        ));
        let base: &dyn EntityBase = villager.as_ref();
        let raw = ptr::from_ref(&base).cast();
        let mut out = Pos { x: 0, y: 0, z: 0 };
        villager
            .get_mob_entity()
            .with_brain(villager.as_ref(), |brain| {
                brain.set(
                    types::HOME,
                    GlobalPos::new(&Dimension::OVERWORLD, BlockPos::new(6, 64, 7)),
                );
                brain.set(
                    types::JOB_SITE,
                    GlobalPos::new(&Dimension::THE_NETHER, BlockPos::new(6, 64, 6)),
                );
                brain.set(
                    types::MEETING_POINT,
                    GlobalPos::new(&Dimension::OVERWORLD, BlockPos::new(9, 64, 9)),
                );
            });
        // SAFETY: the entity remains live and the output is writable during every call.
        let poi = |kind, out| unsafe { villager_poi(raw, kind, out) };
        // SAFETY: the entity remains live while this closure is used.
        let alarm = |active| unsafe { set_villager_alarm(raw, active) };
        assert!(poi(villager_poi_kind::HOME, &raw mut out));
        assert_eq!(out, Pos { x: 6, y: 64, z: 7 });
        assert!(!poi(villager_poi_kind::JOB_SITE, &raw mut out));
        assert!(!poi(u8::MAX, &raw mut out));
        assert!(alarm(true));
        villager
            .get_mob_entity()
            .with_brain(villager.as_ref(), |brain| {
                assert!(brain.is_active(Activity::Hide));
                assert!(brain.get(types::HEARD_BELL_TIME).is_some());
            });
        assert!(alarm(false));
        villager
            .get_mob_entity()
            .with_brain(villager.as_ref(), |brain| {
                assert!(brain.is_active(Activity::Meet));
                assert!(brain.get(types::HEARD_BELL_TIME).is_none());
            });
        drop(villager);
        world.level.shutdown().await;
        drop(world);
        std::fs::remove_dir_all(root)
    }
}
