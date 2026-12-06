#![allow(clippy::unwrap_used)]

use super::{DiscardPlan, journal_discard};
use crate::{
    content,
    menu_checkpoint::{
        DropPlan,
        transfer::{Target, Transfer, entity::EntityStorage},
    },
    saved_data,
};
use moddedmc_api::abi::Str;
use pumpkin_config::{AdvancedConfiguration, BasicConfiguration, TelemetryConfig};
use pumpkin_core::{data::VanillaData, entity::r#type::from_type, server::Server, world::World};
use pumpkin_data::{
    data_component_impl::{CustomDataImpl, EquipmentSlot},
    entity::EntityType,
    item::Item,
    item_stack::ItemStack,
};
use pumpkin_nbt::{Nbt, compound::NbtCompound, tag::NbtTag};
use pumpkin_util::math::{vector2::Vector2, vector3::Vector3};
use pumpkin_world::chunk::{ChunkData, io::Dirtiable};
use std::{
    fs,
    path::Path,
    process::Command,
    sync::{Arc, atomic::Ordering},
    time::Duration,
};
use uuid::Uuid;

const CART: Uuid = Uuid::from_u128(1);
const PIG: Uuid = Uuid::from_u128(2);
const HORSE: Uuid = Uuid::from_u128(3);
const CART_CHUNK: Vector2<i32> = Vector2::new(100, 100);
const DESTINATION: Vector2<i32> = Vector2::new(99, 100);
const CLAIM: &str = "fixture:cart_inventory";
const DISCARD_CUT: &str = "host_before_transfer_retirement";
const PUBLISH_CUT: &str = "host_after_drop_entity_persist";

#[test]
fn lethal_cart_discard_preserves_unflushed_unrelated_mover() -> std::io::Result<()> {
    for boundary in [DISCARD_CUT, PUBLISH_CUT] {
        let root = std::env::temp_dir().join(format!("mmc-cart-discard-{}", Uuid::new_v4()));
        fs::create_dir_all(&root)?;
        let run = |stage| {
            let mut child = Command::new(std::env::current_exe()?);
            child
                .args([
                    "--ignored",
                    "--exact",
                    "entities::archive_discard_tests::lethal_cart_discard_child",
                ])
                .current_dir(&root)
                .env("MODDEDMC_TEST_CART_STAGE", stage)
                .env("MODDEDMC_TEST_CART_BOUNDARY", boundary)
                .env_remove("MODDEDMC_CRASH_AT");
            if stage == "crash" {
                child.env("MODDEDMC_CRASH_AT", boundary);
            }
            child.output()
        };
        let crash = run("crash")?;
        assert!(!crash.status.success(), "{boundary} {crash:?}");
        assert_ne!(crash.status.code(), Some(101), "{boundary} {crash:?}");
        for stage in ["recover", "verify"] {
            let reopened = run(stage)?;
            assert!(reopened.status.success(), "{boundary} {stage} {reopened:?}");
            assert!(String::from_utf8_lossy(&reopened.stdout).contains("1 passed"));
        }
        fs::remove_dir_all(root)?;
    }
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "isolated server and deliberate process termination"]
async fn lethal_cart_discard_child() -> Result<(), Box<dyn std::error::Error>> {
    let stage = std::env::var("MODDEDMC_TEST_CART_STAGE")?;
    let boundary = std::env::var("MODDEDMC_TEST_CART_BOUNDARY")?;
    let root = std::env::current_dir()?;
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
    assert!(crate::native::SERVER.set(server.clone()).is_ok());
    let world = server.worlds.load().first().cloned().ok_or("no world")?;
    if stage == "crash" {
        crash_after_discard_or_publication(&server, &world, &root, &boundary).await
    } else {
        reopen(&server, &world, &root, &stage, &boundary).await
    }
}

fn stacks() -> [NbtCompound; 2] {
    [(&Item::DIAMOND, 7), (&Item::GOLD_INGOT, 3)].map(|(item, count)| {
        let mut stack = ItemStack::new(count, item);
        let mut component = NbtCompound::new();
        component.put_int("fixture:cart_slot", i32::from(count));
        stack.set_data_component(CustomDataImpl::new(component));
        stack.to_nbt().unwrap()
    })
}

async fn saved_roots(world: &World, pos: Vector2<i32>) -> Vec<NbtCompound> {
    let gate = world.level.lock_entity_checkpoint().await;
    let saved = world
        .level
        .saved_entity_checkpoint_chunk(&gate, pos)
        .await
        .unwrap();
    let records = saved.data.lock().unwrap();
    records.clone()
}

#[allow(clippy::too_many_lines)]
async fn crash_after_discard_or_publication(
    server: &Server,
    world: &Arc<World>,
    root: &Path,
    boundary: &str,
) -> Result<(), Box<dyn std::error::Error>> {
    for pos in [CART_CHUNK, DESTINATION] {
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
    let cart_pos = Vector3::new(1600.5, 64.0, 1608.5);
    let horse_pos = Vector3::new(1598.5, 64.0, 1608.5);
    let cart = from_type(&EntityType::INTERACTION, cart_pos, world, CART);
    let pig = from_type(&EntityType::PIG, cart_pos, world, PIG);
    let horse = from_type(&EntityType::HORSE, horse_pos, world, HORSE);
    horse
        .get_living_entity()
        .unwrap()
        .entity_equipment
        .lock()
        .unwrap()
        .put(&EquipmentSlot::SADDLE, ItemStack::new(1, &Item::SADDLE));
    for entity in [&cart, &pig, &horse] {
        assert!(world.add_entity_silent(entity.clone()));
    }
    server.save_all_with_flush(true).await?;
    let source = saved_roots(world, CART_CHUNK).await;
    assert_eq!(source.len(), 2);
    let saved_pig = source
        .iter()
        .find(|record| record.get_uuid("UUID") == Some(PIG))
        .unwrap();
    let destination = saved_roots(world, DESTINATION).await;
    assert!(matches!(&destination[..], [horse] if horse.get_uuid("UUID") == Some(HORSE)));
    assert_eq!(
        destination[0]
            .get_compound("equipment")
            .and_then(|equipment| equipment.get_compound("saddle"))
            .and_then(|saddle| saddle.get_string("id")),
        Some("minecraft:saddle")
    );
    let mut fixture = NbtCompound::new();
    fixture.put_compound("pig", saved_pig.clone());
    fixture.put_compound("horse", destination[0].clone());
    fs::write(
        root.join("fixture.nbt"),
        Nbt::from(fixture).write_canonical(),
    )?;

    // The ordinary destination snapshot has the moved pig, but the durable
    // source still owns it until both snapshots can be written.
    pig.get_entity().set_pos(horse_pos);
    cart.get_entity().set_custom_data(
        "moddedmc",
        "native_actor_data",
        NbtTag::ByteArray(Box::new([0])),
    );
    server.save_all().await?;
    for (pos, contains_pig) in [(CART_CHUNK, false), (DESTINATION, true)] {
        let chunk = world.level.get_entity_chunk_sync(&pos).unwrap();
        assert!(chunk.is_dirty());
        assert_eq!(
            chunk
                .data
                .lock()
                .unwrap()
                .iter()
                .any(|root| root.get_uuid("UUID") == Some(PIG)),
            contains_pig
        );
    }

    saved_data::register("fixture", vec![(1, "cart_inventory".into())]);
    let mut claim = NbtCompound::new();
    claim.put_list(
        &CART.to_string(),
        stacks().map(NbtTag::Compound).into_iter().collect(),
    );
    let claim = Nbt::from(claim).write_canonical();
    let retired = Nbt::from(NbtCompound::new()).write_canonical();
    // SAFETY: the fixture owns the world and archive bytes for this call.
    assert!(unsafe {
        (saved_data::SAVED_DATA.base.commit)(
            std::ptr::from_ref(world.as_ref()).cast(),
            1,
            Str::new(&claim),
        )
    });
    let plan = |record: &[u8]| {
        let record = content::read_nbt(record).unwrap();
        assert_eq!(record.get_uuid("UUID"), Some(CART));
        assert!(record.get("Passengers").is_none());
        assert_eq!(
            record
                .get_compound("data")
                .unwrap()
                .get_compound("moddedmc")
                .unwrap()
                .get_byte_array("native_actor_data"),
            Some([0].as_slice())
        );
        Some(DiscardPlan {
            replacement: Some(retired.to_vec()),
            stacks: stacks()
                .map(|stack| Nbt::from(stack).write_canonical().to_vec())
                .into(),
            invalid: false,
        })
    };
    tokio::time::timeout(Duration::from_secs(5), async {
        while journal_discard(world, cart.get_entity(), 1, Some(&claim), plan).is_none() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await?;
    assert_eq!(boundary, PUBLISH_CUT, "discard crash boundary was missed");
    assert_eq!(
        saved_roots(world, CART_CHUNK).await.as_slice(),
        std::slice::from_ref(saved_pig)
    );
    assert_eq!(saved_roots(world, DESTINATION).await, destination);
    assert!(world.get_entity_by_uuid(CART).is_none());
    for (pos, count) in [(CART_CHUNK, 0), (DESTINATION, 2)] {
        let chunk = world.level.get_entity_chunk_sync(&pos).unwrap();
        assert!(chunk.is_dirty());
        assert_eq!(chunk.data.lock().unwrap().len(), count);
    }
    saved_data::publish_drops(server).await;
    Err("publication crash boundary was missed".into())
}

fn queued_outputs(staged: &NbtCompound, boundary: &str) -> Vec<DropPlan> {
    let bytes = |key: &str| {
        staged
            .get_byte_array(key)
            .unwrap()
            .iter()
            .map(|byte| byte.cast_unsigned())
            .collect::<Vec<_>>()
    };
    if boundary == DISCARD_CUT {
        let (key, _) = staged
            .child_tags
            .iter()
            .find(|(key, _)| key.starts_with("@transfer/"))
            .unwrap();
        let id = Uuid::parse_str(key.strip_prefix("@transfer/").unwrap()).unwrap();
        return Transfer::decode(id, &bytes(key))
            .unwrap()
            .edits
            .into_iter()
            .filter_map(|edit| match edit.target {
                Target::Publication(id) => {
                    Some(DropPlan::decode(id, &edit.after.unwrap()).unwrap())
                }
                _ => None,
            })
            .collect();
    }
    staged
        .child_tags
        .keys()
        .filter_map(|key| {
            let id = Uuid::parse_str(key.strip_prefix("@drop/")?).unwrap();
            Some(DropPlan::decode(id, &bytes(key)).unwrap())
        })
        .collect()
}

async fn reopen(
    server: &Server,
    world: &World,
    root: &Path,
    stage: &str,
    boundary: &str,
) -> Result<(), Box<dyn std::error::Error>> {
    let fixture_path = root.join("fixture.nbt");
    let mut fixture = content::read_nbt(&fs::read(&fixture_path)?).unwrap();
    let path = saved_data::world_save_path(world);
    let staged = content::read_nbt(&fs::read(&path)?).unwrap();
    let settled = {
        let mut tag = NbtCompound::new();
        let retired = Nbt::from(NbtCompound::new()).write_canonical();
        tag.put(
            CLAIM,
            NbtTag::ByteArray(retired.iter().map(|byte| byte.cast_signed()).collect()),
        );
        tag
    };
    assert_eq!(staged.get(CLAIM), settled.get(CLAIM));

    let outputs = if stage == "recover" {
        assert_eq!(
            staged.child_tags.len(),
            if boundary == DISCARD_CUT { 2 } else { 3 }
        );
        let outputs: Vec<_> = queued_outputs(&staged, boundary)
            .into_iter()
            .map(|plan| plan.record)
            .collect();
        let before = saved_roots(world, CART_CHUNK).await;
        let pig = fixture.get_compound("pig").unwrap();
        assert!(before.contains(pig));
        assert_eq!(before.len(), if boundary == DISCARD_CUT { 1 } else { 2 });
        assert!(
            before
                .iter()
                .all(|record| record == pig || outputs.contains(record))
        );
        fixture.put_list(
            "outputs",
            outputs.iter().cloned().map(NbtTag::Compound).collect(),
        );
        fs::write(&fixture_path, Nbt::from(fixture.clone()).write_canonical())?;
        outputs
    } else {
        assert_eq!(stage, "verify");
        assert_eq!(staged, settled);
        fixture
            .get_list("outputs")
            .unwrap()
            .iter()
            .map(|tag| tag.extract_compound().unwrap().clone())
            .collect()
    };
    assert_eq!(outputs.len(), 2);
    assert_ne!(outputs[0].get_uuid("UUID"), outputs[1].get_uuid("UUID"));
    for stack in stacks() {
        assert_eq!(
            outputs
                .iter()
                .filter(|record| record.get_compound("Item") == Some(&stack))
                .count(),
            1
        );
    }
    let pig = fixture.get_compound("pig").unwrap();
    let horse = fixture.get_compound("horse").unwrap();
    for _ in 0..2 {
        saved_data::recover_transfers(
            &path,
            &mut EntityStorage {
                server,
                root: &world.level.level_folder.root_folder,
            },
        )
        .unwrap();
        saved_data::publish_drops(server).await;
        assert_eq!(content::read_nbt(&fs::read(&path)?), Some(settled.clone()));
        let source = saved_roots(world, CART_CHUNK).await;
        assert_eq!(source.len(), 3);
        assert!(source.contains(pig) && outputs.iter().all(|record| source.contains(record)));
        assert_eq!(
            saved_roots(world, DESTINATION).await.as_slice(),
            std::slice::from_ref(horse)
        );
        assert_eq!(world.entity_uuid_locations(CART), Some((vec![], vec![])));
        for (id, pos) in std::iter::once((HORSE, DESTINATION))
            .chain(std::iter::once((PIG, CART_CHUNK)))
            .chain(
                outputs
                    .iter()
                    .map(|record| (record.get_uuid("UUID").unwrap(), CART_CHUNK)),
            )
        {
            assert_eq!(world.entity_uuid_locations(id), Some((vec![], vec![pos])));
        }
    }
    Ok(())
}
