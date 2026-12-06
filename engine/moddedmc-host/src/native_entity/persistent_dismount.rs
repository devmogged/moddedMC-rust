use std::sync::Arc;

use moddedmc_api::abi::{EntityRef, MAX_ENTITY_DATA_BYTES, Str, WorldRef};
use pumpkin_core::{
    entity::{Entity, EntityBase},
    server::Server,
    world::World,
};
use pumpkin_nbt::{compound::NbtCompound, tag::NbtTag};
use pumpkin_util::math::{position::BlockPos, vector2::Vector2};
use pumpkin_world::SavedEntityUuidLocation;
use tokio::sync::MutexGuard;
use uuid::Uuid;

use super::{DATA_KEY, DATA_NAMESPACE, seated_carrier};
use crate::{
    content,
    menu_checkpoint::{
        dimension_key,
        transfer::{
            Transfer,
            block::wait,
            passenger::{DismountLayout, DismountStorage, DismountTarget},
        },
    },
    saved_data::{self, TransferOutcome},
};

pub(super) unsafe extern "C" fn dismount_persistent(
    world: WorldRef,
    raw: EntityRef,
    passenger_id: i32,
    expected: Str,
) -> bool {
    if !content::in_world_tick(world) || expected.len > MAX_ENTITY_DATA_BYTES {
        return false;
    }
    // SAFETY: the caller borrows the active world, actor, and payload for this call.
    let (Some(world), Some(actor)) = (unsafe { content::world(world) }, unsafe {
        content::entity(raw)
    }) else {
        return false;
    };
    let Some(vehicle) = seated_carrier(actor) else {
        return false;
    };
    let Some(rider) = world.get_entity_by_id(passenger_id) else {
        return false;
    };
    // SAFETY: the caller keeps the payload valid for reads of expected.len bytes for this call.
    let expected = unsafe { expected.bytes() };
    checkpoint(world, vehicle, &rider, expected).is_some()
}

fn checkpoint(
    world: &World,
    vehicle: &dyn EntityBase,
    rider: &Arc<dyn EntityBase>,
    expected: &[u8],
) -> Option<()> {
    checkpoint_with(world, vehicle, rider, expected, || {})
}

fn checkpoint_with(
    world: &World,
    vehicle: &dyn EntityBase,
    rider: &Arc<dyn EntityBase>,
    expected: &[u8],
    before_saved_lookup: impl FnOnce(),
) -> Option<()> {
    let actor = vehicle.get_entity();
    let passenger = rider.get_entity();
    let prepared = actor.checkpoint_dismount_plan(rider)?;
    if !actor.approve_checkpoint_dismount(passenger, prepared) {
        return None;
    }

    let server = world.server.upgrade()?;
    let worlds = server.worlds.load_full();
    let root = &world.level.level_folder.root_folder;
    let peers: Vec<_> = worlds
        .iter()
        .filter(|world| world.level.level_folder.root_folder == *root)
        .collect();
    let gates: Vec<_> = peers
        .iter()
        .map(|peer| peer.try_entity_checkpoint())
        .collect::<Option<_>>()?;
    let own = peers
        .iter()
        .position(|peer| std::ptr::eq(world, peer.as_ref()))?;
    let gate = &gates[own];
    let _vehicle_mutation = actor.try_checkpoint_mutation()?;
    let _passenger_mutation = passenger.try_checkpoint_mutation()?;
    if !std::ptr::eq(world, actor.world.load().as_ref())
        || !std::ptr::eq(world.get_entity_by_id(actor.entity_id)?.get_entity(), actor)
        || !Arc::ptr_eq(&world.get_entity_by_id(passenger.entity_id)?, rider)
        || actor.checkpoint_dismount_plan(rider)? != prepared
    {
        return None;
    }
    let Some(NbtTag::ByteArray(payload)) = actor.get_custom_data(DATA_NAMESPACE, DATA_KEY) else {
        return None;
    };
    if !payload
        .iter()
        .map(|byte| byte.cast_unsigned())
        .eq(expected.iter().copied())
    {
        return None;
    }

    before_saved_lookup();
    let source = actor.chunk_pos.load();
    let destination = BlockPos::floored_v(prepared.position).chunk_position();
    let saved = saved_entity_locations(&server, &peers, &gates, own, [actor, passenger], source)?;
    let source = [source.x, source.y];
    let target = DismountTarget {
        layout: DismountLayout::Saved {
            prior: saved[1].filter(|&pos| pos != source),
        },
        dimension: dimension_key(world)?,
        source,
        destination: [destination.x, destination.y],
        vehicle: actor.entity_uuid,
        passenger: passenger.entity_uuid,
    };

    if actor.checkpoint_dismount_plan(rider)? != prepared || !vehicle.saves_with_chunk() {
        return None;
    }
    let mut mounted = NbtCompound::new();
    vehicle.write_nbt(&mut mounted);
    let publish = || actor.publish_checkpoint_dismount(rider, prepared);
    let mut storage = DismountStorage {
        server: &server,
        world,
        gate,
        publish: Some(&publish),
    };
    let cart_pos = actor.pos.load();
    let mounted_pos =
        pumpkin_util::math::vector3::Vector3::new(cart_pos.x, passenger.pos.load().y, cart_pos.z);
    let kind = format!("minecraft:{}", passenger.entity_type.resource_name);
    let edit = storage.plan(
        target,
        &mounted,
        prepared.position,
        saved,
        &kind,
        mounted_pos,
    )?;
    let transfer = Transfer {
        id: Uuid::new_v4(),
        edits: vec![edit],
    };
    match saved_data::commit_transfer(&saved_data::world_save_path(world), &transfer, &mut storage)
    {
        TransferOutcome::Rejected(_) => None,
        TransferOutcome::CommittedPending(_) => {
            saved_data::fail_stop("native passenger dismount requires recovery")
        }
        TransferOutcome::Applied => Some(()),
    }
}

fn saved_entity_locations(
    server: &Server,
    peers: &[&Arc<World>],
    gates: &[MutexGuard<'_, ()>],
    own: usize,
    entities: [&Entity; 2],
    source: Vector2<i32>,
) -> Option<[Option<[i32; 2]>; 2]> {
    let mut saved = [None; 2];
    for (index, (peer, peer_gate)) in peers.iter().zip(gates).enumerate() {
        wait(server, peer.level.drain_entity_checkpoint_writes(peer_gate)).ok()?;
        for (slot, entity) in entities.into_iter().enumerate() {
            let id = entity.entity_uuid;
            let (live, dormant) = peer.entity_uuid_locations(id)?;
            let disk = match peer.level.unique_saved_entity_uuid_location(peer_gate, id) {
                SavedEntityUuidLocation::Unproven => return None,
                SavedEntityUuidLocation::Absent => None,
                SavedEntityUuidLocation::Unique(pos) => Some(pos),
            };
            let active = peer
                .level
                .dirty_active_entity_uuid_locations(peer_gate, id)?;
            if index != own {
                if !(live.is_empty() && disk.is_none() && dormant.is_empty() && active.is_empty()) {
                    return None;
                }
                continue;
            }
            if live.as_slice() != [entity.chunk_pos.load()] {
                return None;
            }
            if slot == 0 && disk.is_some_and(|pos| pos != source) {
                return None;
            }
            if dormant.iter().any(|pos| {
                slot == 0
                    || Some(*pos) != disk
                    || peer
                        .level
                        .get_entity_chunk_sync(pos)
                        .is_some_and(|chunk| chunk.live.load(std::sync::atomic::Ordering::Acquire))
            }) || active
                .iter()
                .any(|&pos| pos != source && (slot == 0 || Some(pos) != disk))
            {
                return None;
            }
            saved[slot] = disk.map(|pos| [pos.x, pos.y]);
        }
    }
    Some(saved)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use pumpkin_config::{AdvancedConfiguration, BasicConfiguration, TelemetryConfig};
    use pumpkin_core::{data::VanillaData, entity::r#type::from_type, server::Server};
    use pumpkin_data::{
        data_component_impl::{CustomDataImpl, EquipmentSlot},
        entity::EntityType,
        item::Item,
        item_stack::ItemStack,
    };
    use pumpkin_util::math::{vector2::Vector2, vector3::Vector3};
    use pumpkin_world::{chunk::ChunkData, chunk::io::Dirtiable};
    use std::{fs, path::Path, process::Command, sync::atomic::Ordering, time::Duration};

    const SOURCE: Vector2<i32> = Vector2::new(100, 100);
    const DESTINATION: Vector2<i32> = Vector2::new(99, 100);
    const PRIOR: Vector2<i32> = Vector2::new(98, 100);
    const ROWS: [Vector2<i32>; 3] = [SOURCE, DESTINATION, PRIOR];
    const HORSE: Uuid = Uuid::from_u128(2136);
    const CART: Uuid = Uuid::from_u128(2137);
    const PIGS: [Uuid; 3] = [
        Uuid::from_u128(2138),
        Uuid::from_u128(2139),
        Uuid::from_u128(2140),
    ];
    const CART_POS: Vector3<f64> = Vector3::new(1600.5, 64.0, 1608.5);
    const EXIT: Vector3<f64> = Vector3::new(1598.5, 64.0, 1608.5);
    const PRIOR_POS: Vector3<f64> = Vector3::new(1570.5, 64.0, 1608.5);
    const COMMIT: &str = "host_after_transfer_commit";
    const SOURCE_WRITE: &str = "host_after_passenger_dismount_source";
    const PRIOR_WRITE: &str = "host_after_passenger_dismount_prior";

    #[test]
    fn prior_horse_recovery_preserves_all_three_saved_rows() -> std::io::Result<()> {
        for (dormant, boundary) in [(true, COMMIT), (false, SOURCE_WRITE), (true, PRIOR_WRITE)] {
            let root = std::env::temp_dir().join(format!("mmc-dismount-prior-{}", Uuid::new_v4()));
            fs::create_dir_all(&root)?;
            for stage in ["crash", "recover", "verify"] {
                let mut child = Command::new(std::env::current_exe()?);
                child
                    .args([
                        "--ignored",
                        "--exact",
                        "native_entity::persistent_dismount::tests::prior_horse_recovery_child",
                    ])
                    .current_dir(&root)
                    .env("MODDEDMC_TEST_HORSE_STAGE", stage)
                    .env("MODDEDMC_TEST_HORSE_BOUNDARY", boundary)
                    .env(
                        "MODDEDMC_TEST_HORSE_DORMANT",
                        if dormant { "1" } else { "0" },
                    )
                    .env_remove("MODDEDMC_CRASH_AT");
                if stage == "crash" {
                    child.env("MODDEDMC_CRASH_AT", boundary);
                }
                let result = child.output()?;
                if stage == "crash" {
                    assert!(
                        !result.status.success() && result.status.code() != Some(101),
                        "{boundary} {result:?}"
                    );
                } else {
                    assert!(
                        result.status.success()
                            && String::from_utf8_lossy(&result.stdout).contains("1 passed"),
                        "{boundary} {stage} {result:?}"
                    );
                }
            }
            fs::remove_dir_all(&root)?;
        }
        Ok(())
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    #[ignore = "isolated server and deliberate process termination"]
    async fn prior_horse_recovery_child() -> Result<(), Box<dyn std::error::Error>> {
        let root = std::env::current_dir()?;
        let stage = std::env::var("MODDEDMC_TEST_HORSE_STAGE")?;
        let boundary = std::env::var("MODDEDMC_TEST_HORSE_BOUNDARY")?;
        let server = Server::new(
            BasicConfiguration {
                default_level_name: root.join("world").to_string_lossy().into_owned(),
                allow_nether: false,
                allow_end: false,
                ..Default::default()
            },
            AdvancedConfiguration::default(),
            TelemetryConfig::default(),
            VanillaData::default(),
            vec![],
        )
        .await?;
        let world = server.worlds.load().first().cloned().ok_or("no world")?;
        if stage == "crash" {
            let dormant = std::env::var("MODDEDMC_TEST_HORSE_DORMANT")? == "1";
            crash_with_prior_horse(&server, &world, &root, dormant).await?;
            return Err(format!("checkpoint returned before {boundary}").into());
        }

        let witness = content::read_nbt(&fs::read(root.join("rows.nbt"))?).unwrap();
        if stage == "recover" {
            let prior = saved_roots(&world, PRIOR).await;
            assert_eq!(
                prior
                    .iter()
                    .any(|record| record.get_uuid("UUID") == Some(HORSE)),
                boundary != PRIOR_WRITE
            );
            let source = saved_roots(&world, SOURCE).await;
            let cart = source
                .iter()
                .find(|record| record.get_uuid("UUID") == Some(CART))
                .unwrap();
            assert_eq!(
                Some(cart) == witness.get_compound("cart"),
                boundary == COMMIT
            );
            assert_eq!(saved_roots(&world, DESTINATION).await.len(), 1);
        }
        assert!(crate::menu_checkpoint::transfer::recover_startup(&server));
        for ((pos, pig), key) in ROWS
            .into_iter()
            .zip(PIGS)
            .zip(["source", "destination", "prior"])
        {
            let records = saved_roots(&world, pos).await;
            let unrelated = records
                .iter()
                .find(|record| record.get_uuid("UUID") == Some(pig))
                .unwrap();
            assert_eq!(Some(unrelated), witness.get_compound(key));
            assert_eq!(records.len(), if pos == PRIOR { 1 } else { 2 });
            if pos == SOURCE {
                let cart = records
                    .iter()
                    .find(|record| record.get_uuid("UUID") == Some(CART))
                    .unwrap();
                assert!(cart.get("Passengers").is_none());
            } else if pos == DESTINATION {
                let horse = records
                    .iter()
                    .find(|record| record.get_uuid("UUID") == Some(HORSE))
                    .unwrap();
                assert_eq!(horse.get_string("id"), Some("minecraft:horse"));
                assert_eq!(
                    horse.get_list("Pos"),
                    Some([EXIT.x.into(), EXIT.y.into(), EXIT.z.into()].as_slice())
                );
                assert_eq!(
                    horse.get_compound("equipment"),
                    witness.get_compound("equipment")
                );
                assert!(horse.get("Passengers").is_none());
                assert!(horse.get("moddedmc_seat").is_none());
            }
        }
        world.level.shutdown().await;
        Ok(())
    }

    async fn saved_roots(world: &World, pos: Vector2<i32>) -> Vec<NbtCompound> {
        let gate = world.level.lock_entity_checkpoint().await;
        world
            .passenger_checkpoint_records(&gate, pos, false)
            .await
            .unwrap()
    }

    #[allow(clippy::too_many_lines)]
    async fn crash_with_prior_horse(
        server: &Server,
        world: &Arc<World>,
        root: &Path,
        dormant: bool,
    ) -> Result<(), Box<dyn std::error::Error>> {
        for pos in ROWS {
            world
                .level
                .loaded_chunks
                .insert(pos, ChunkData::empty_sync(pos.x, pos.y));
            world
                .level
                .get_entity_chunk(pos)
                .await
                .live
                .store(true, Ordering::Release);
        }
        let cart = from_type(&EntityType::INTERACTION, CART_POS, world, CART);
        let horse = from_type(&EntityType::HORSE, PRIOR_POS, world, HORSE);
        for (id, pos) in PIGS.into_iter().zip([CART_POS, EXIT, PRIOR_POS]) {
            assert!(world.add_entity_silent(from_type(&EntityType::PIG, pos, world, id)));
        }
        assert!(world.add_entity_silent(cart.clone()));
        assert!(world.add_entity_silent(horse.clone()));
        server.save_all_with_flush(true).await?;

        let mut witness = NbtCompound::new();
        for ((pos, pig), key) in ROWS
            .into_iter()
            .zip(PIGS)
            .zip(["source", "destination", "prior"])
        {
            let records = saved_roots(world, pos).await;
            assert_eq!(records.len(), if pos == DESTINATION { 1 } else { 2 });
            witness.put_compound(
                key,
                records
                    .iter()
                    .find(|record| record.get_uuid("UUID") == Some(pig))
                    .unwrap()
                    .clone(),
            );
            if pos == SOURCE {
                witness.put_compound(
                    "cart",
                    records
                        .iter()
                        .find(|record| record.get_uuid("UUID") == Some(CART))
                        .unwrap()
                        .clone(),
                );
            } else if pos == PRIOR {
                let old = records
                    .iter()
                    .find(|record| record.get_uuid("UUID") == Some(HORSE))
                    .unwrap();
                assert!(
                    old.get_compound("equipment")
                        .and_then(|eq| eq.get_compound("body"))
                        .is_none()
                );
            }
        }

        let mut component = NbtCompound::new();
        component.put_int("SiegeArmor", 73);
        let mut armor = ItemStack::new(1, &Item::DIAMOND_HORSE_ARMOR);
        armor.set_data_component(CustomDataImpl::new(component));
        {
            let mut equipment = horse
                .get_living_entity()
                .unwrap()
                .entity_equipment
                .lock()
                .unwrap();
            equipment.put(&EquipmentSlot::SADDLE, ItemStack::new(1, &Item::SADDLE));
            let _ = equipment.put(&EquipmentSlot::BODY, armor);
        }
        let mut horse_nbt = NbtCompound::new();
        horse.write_nbt(&mut horse_nbt);
        witness.put_compound(
            "equipment",
            horse_nbt.get_compound("equipment").unwrap().clone(),
        );
        fs::write(
            root.join("rows.nbt"),
            pumpkin_nbt::Nbt::from(witness).write_canonical(),
        )?;

        let actor = cart.get_entity();
        assert!(actor.configure_stable_seats(1));
        assert!(actor.set_stable_seat_dismounts(vec![[-2.0, 0.0, 0.0]]));
        actor.set_custom_data(DATA_NAMESPACE, DATA_KEY, NbtTag::ByteArray(Box::new([7])));
        horse.get_entity().set_pos(CART_POS);
        actor.add_passenger_silently(cart.clone(), horse.clone());
        server.save_all().await?;
        if dormant {
            world.remove_entities_in_chunks([PRIOR]).await;
        }
        let cached = world.level.get_entity_chunk_sync(&PRIOR).unwrap();
        assert_eq!(cached.live.load(Ordering::Acquire), !dormant);
        assert!(cached.is_dirty());
        assert!(
            !cached
                .data
                .lock()
                .unwrap()
                .iter()
                .any(|record| record.get_uuid("UUID") == Some(HORSE))
        );
        assert!(world.entity_uuid_locations(HORSE).unwrap().1.is_empty());

        checkpoint_with(world, cart.as_ref(), &horse, &[7], || {
            if dormant {
                // The cleanup task cannot admit its snapshot while checkpoint owns the gate.
                world.level.clean_entity_chunks([PRIOR]);
            }
        })
        .ok_or("prior horse checkpoint rejected")?;
        Ok(())
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    #[allow(clippy::too_many_lines)]
    async fn plain_save_all_allows_live_dismount_without_flushing_unrelated_movers()
    -> Result<(), Box<dyn std::error::Error>> {
        let root = std::env::temp_dir().join(format!("mmc-dismount-{}", Uuid::new_v4()));
        let server = Server::new(
            BasicConfiguration {
                default_level_name: root.to_string_lossy().into_owned(),
                allow_nether: false,
                allow_end: false,
                ..Default::default()
            },
            AdvancedConfiguration::default(),
            TelemetryConfig::default(),
            VanillaData::default(),
            vec![],
        )
        .await?;
        let world = server.worlds.load().first().cloned().ok_or("no world")?;
        let source = Vector2::new(100, 100);
        let destination = Vector2::new(99, 100);
        let other = Vector2::new(98, 100);
        for pos in [source, destination, other] {
            world
                .level
                .loaded_chunks
                .insert(pos, ChunkData::empty_sync(pos.x, pos.y));
            world
                .level
                .get_entity_chunk(pos)
                .await
                .live
                .store(true, Ordering::Release);
        }

        let spawn = |kind: &'static EntityType, pos| {
            let entity = from_type(kind, pos, &world, Uuid::new_v4());
            assert!(world.add_entity_silent(entity.clone()));
            entity
        };
        let cart_pos = Vector3::new(1600.5, 64.0, 1608.5);
        let exit = Vector3::new(1598.5, 64.0, 1608.5);
        let cart = spawn(&EntityType::INTERACTION, cart_pos);
        let horse = spawn(&EntityType::HORSE, cart_pos);
        let mover = spawn(&EntityType::PIG, cart_pos);
        let destination_pig = spawn(&EntityType::PIG, exit);
        let actor = cart.get_entity();
        let rider = horse.get_entity();
        let mover_id = mover.get_entity().entity_uuid;
        let pig_id = destination_pig.get_entity().entity_uuid;
        assert!(actor.configure_stable_seats(1));
        assert!(actor.set_stable_seat_dismounts(vec![[-2.0, 0.0, 0.0]]));
        actor.add_passenger_silently(cart.clone(), horse.clone());
        actor.set_custom_data(DATA_NAMESPACE, DATA_KEY, NbtTag::ByteArray(Box::new([7])));

        server.save_all_with_flush(true).await?;
        mover
            .get_entity()
            .set_pos(Vector3::new(1570.5, 64.0, 1608.5));
        horse
            .get_living_entity()
            .unwrap()
            .entity_equipment
            .lock()
            .unwrap()
            .put(&EquipmentSlot::SADDLE, ItemStack::new(1, &Item::SADDLE));
        server.save_all().await?;
        for pos in [source, destination, other] {
            assert!(world.level.get_entity_chunk_sync(&pos).unwrap().is_dirty());
        }

        tokio::time::timeout(Duration::from_secs(5), async {
            while checkpoint(&world, cart.as_ref(), &horse, &[7]).is_none() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await?;
        assert!(rider.get_vehicle().is_none());
        assert_eq!(rider.pos.load(), exit);

        let horse_id = rider.entity_uuid;
        let gate = world.level.lock_entity_checkpoint().await;
        let from = world
            .passenger_checkpoint_records(&gate, source, true)
            .await?;
        assert!(
            from.iter()
                .any(|record| record.get_uuid("UUID") == Some(mover_id))
        );
        let saved_cart = from
            .iter()
            .find(|record| record.get_uuid("UUID") == Some(actor.entity_uuid))
            .unwrap();
        assert!(saved_cart.get("Passengers").is_none());
        let to = world
            .passenger_checkpoint_records(&gate, destination, true)
            .await?;
        assert!(
            to.iter()
                .any(|record| record.get_uuid("UUID") == Some(pig_id))
        );
        let saved = to
            .iter()
            .find(|record| record.get_uuid("UUID") == Some(horse_id))
            .unwrap();
        assert_eq!(
            saved
                .get_compound("equipment")
                .and_then(|tag| tag.get_compound("saddle"))
                .and_then(|tag| tag.get_string("id")),
            Some("minecraft:saddle"),
        );
        assert!(
            world
                .passenger_checkpoint_records(&gate, other, true)
                .await?
                .is_empty()
        );
        drop(gate);

        // Flush the pending ordinary snapshots without taking a new live snapshot.
        world.level.save_and_flush().await?;
        let gate = world.level.lock_entity_checkpoint().await;
        let from = world
            .passenger_checkpoint_records(&gate, source, true)
            .await?;
        assert!(matches!(&from[..], [record] if record == saved_cart));
        let to = world
            .passenger_checkpoint_records(&gate, destination, true)
            .await?;
        assert_eq!(to.len(), 2);
        assert!(to.contains(saved));
        assert!(
            to.iter()
                .any(|record| record.get_uuid("UUID") == Some(pig_id))
        );
        let moved = world
            .passenger_checkpoint_records(&gate, other, true)
            .await?;
        assert!(matches!(&moved[..], [record] if record.get_uuid("UUID") == Some(mover_id)));
        drop(gate);

        world.level.shutdown().await;
        std::fs::remove_dir_all(root)?;
        Ok(())
    }
}
