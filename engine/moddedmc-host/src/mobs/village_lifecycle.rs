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
            // SAFETY: the world remains live and borrowed throughout both calls.
            unsafe {
                assert_eq!(raid_environment_allows_start(raw, pos), expected);
                assert_eq!(raid_environment_allows_start(raw, Pos { x: 80, ..pos }), -1);
            }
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
            Block, HorizontalFacingExt,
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

        // SAFETY: both entity handles live through these calls in the test world.
        unsafe {
            assert!(start_bed_sleep(first, bed));
            assert_eq!(mob_sleeping(first), 1);
            assert!(occupied(head) && occupied(foot));
            assert!(!start_bed_sleep(second, bed));
            assert_eq!(mob_sleeping(second), 0);
            assert!(stop_bed_sleep(first));
            assert!(!occupied(head) && !occupied(foot));
            assert!(start_bed_sleep(second, bed));
            assert!(stop_bed_sleep(second));
        }

        world.level.shutdown().await;
        drop(world);
        std::fs::remove_dir_all(root)
    }

    #[tokio::test]
    async fn patrol_leader_and_village_proximity_follow_native_state() -> std::io::Result<()> {
        use crate::mobs::{
            close_to_village, configure_raider_patrol, raid_member, raid_wave_leader,
        };
        use pumpkin_core::{entity::r#type::from_type, world::raid::Raid};
        use pumpkin_data::{data_component_impl::EquipmentSlot, item::Item, poi_type::PoiType};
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
        let destination = Pos { x: 100, ..center };
        let raw_world = ptr::from_ref(world.as_ref()).cast();

        // SAFETY: the world and entity handles remain live for every call.
        unsafe {
            assert!(!configure_raider_patrol(
                raw,
                Pos {
                    x: i32::MIN,
                    ..center
                },
                true,
                true
            ));
            assert!(!raider.is_patrolling());
            assert!(configure_raider_patrol(raw, destination, true, true));
            assert!(!raid_wave_leader(raw));
            assert_eq!(close_to_village(raw_world, center, 2), 0);
            assert_eq!(close_to_village(raw_world, destination, 2), -1);
            assert_eq!(close_to_village(raw_world, center, u32::MAX), -1);
        }
        assert!(raider.is_patrol_leader() && raider.is_patrolling() && raider.can_join_raid());
        assert_eq!(raider.get_patrol_target(), Some(BlockPos::new(100, 64, 8)));
        let equipment = raider
            .get_mob_entity()
            .living_entity
            .entity_equipment
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        assert_eq!(
            equipment.get(&EquipmentSlot::HEAD).item.id,
            Item::WHITE_BANNER.id
        );
        drop(equipment);

        let uuid = entity.get_entity().entity_uuid;
        let mut raid = Raid::new(1, BlockPos::new(8, 64, 8), Difficulty::Normal);
        raid.join_raid(1, uuid, &base);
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

        let home = BlockPos::new(6, 64, 7);
        let mut pois = world
            .portal_poi
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        assert!(pois.add_poi(home, PoiType::Home));
        drop(pois);
        // SAFETY: the world and entity handles remain live for every call.
        unsafe {
            assert_eq!(close_to_village(raw_world, center, 2), 0);
            assert!(raid_member(raw_world, raw));
            assert!(raid_wave_leader(raw));
            assert!(!configure_raider_patrol(raw, center, false, false));
        }
        assert!(
            world
                .portal_poi
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .acquire_ticket(&home)
        );
        // SAFETY: the world remains live during the call.
        assert_eq!(unsafe { close_to_village(raw_world, center, 0) }, 1);

        if let Some(raid) = world
            .raids
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get_mut(1)
        {
            raid.stop(&world);
        }
        assert_eq!(raider.get_raider_data().raid_id.load(), None);
        // SAFETY: the world and entity remain borrowed during both calls.
        unsafe {
            assert!(!raid_member(raw_world, raw));
            assert!(!raid_wave_leader(raw));
        }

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
        // SAFETY: the entity handle and output are live throughout these calls.
        unsafe {
            assert!(villager_poi(raw, villager_poi_kind::HOME, &raw mut out));
            assert_eq!(out, Pos { x: 6, y: 64, z: 7 });
            assert!(!villager_poi(
                raw,
                villager_poi_kind::JOB_SITE,
                &raw mut out
            ));
            assert!(!villager_poi(raw, u8::MAX, &raw mut out));
            assert!(set_villager_alarm(raw, true));
        }
        villager
            .get_mob_entity()
            .with_brain(villager.as_ref(), |brain| {
                assert!(brain.is_active(Activity::Hide));
                assert!(brain.get(types::HEARD_BELL_TIME).is_some());
            });
        // SAFETY: the entity remains borrowed for this call.
        assert!(unsafe { set_villager_alarm(raw, false) });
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
