//! Runs the actual packaged Lootr DLL against a server-owned simulated player.
//! Each policy needs a new process because native registration is process-global.
use pumpkin_config::{AdvancedConfiguration, BasicConfiguration, TelemetryConfig};
use pumpkin_core::{
    data::VanillaData,
    entity::{EntityBase, player::Player},
    net::{ClientPlatform, GameProfile, PlayerConfig, SimulatedPlayerClient},
    server::Server,
};
use pumpkin_data::Block;
use pumpkin_nbt::compound::NbtCompound;
use pumpkin_util::{
    GameMode,
    math::{position::BlockPos, vector2::Vector2, vector3::Vector3},
};
use pumpkin_world::{chunk::ChunkData, world::BlockFlags};
use std::{env, path::PathBuf, sync::Arc};

#[tokio::test(flavor = "multi_thread")]
#[ignore = "requires the packaged Lootr mod; run scripts/test-lootr-simulated-break.ps1"]
async fn simulated_player_break_policy() -> Result<(), Box<dyn std::error::Error>> {
    let root = PathBuf::from(env::var("MODDEDMC_TEST_LOOTR_RUN")?);
    let allowed: bool = env::var("MODDEDMC_TEST_LOOTR_FAKE_BREAK")?.parse()?;
    // This test binary has exactly one test and runs in a dedicated process.
    env::set_current_dir(&root)?;
    let stage = |name: &str| std::fs::write("fixture-stage.txt", name);
    let basic = BasicConfiguration {
        default_level_name: "world".into(),
        allow_nether: false,
        allow_end: false,
        spawn_protection: 0,
        ..Default::default()
    };
    let mut advanced = AdvancedConfiguration::default();
    moddedmc_host::open_world(&basic.get_world_path(), &mut advanced)?;
    stage("opened content registry")?;
    let server = Server::new(
        basic,
        advanced,
        TelemetryConfig::default(),
        VanillaData::default(),
        vec![],
    )
    .await?;
    stage("created server")?;
    moddedmc_host::attach(&server);
    stage("attached content host")?;
    let world = server.worlds.load().first().cloned().ok_or("No world")?;
    world
        .level
        .loaded_chunks
        .insert(Vector2::new(0, 0), ChunkData::empty_sync(0, 0));
    let chest = Block::from_name("lootr:chest").ok_or("Lootr did not register")?;
    let position = BlockPos::new(8, 100, 8);
    let ordinary = BlockPos::new(9, 100, 8);
    let state = chest.default_state.id;
    for pos in [position, ordinary] {
        world.set_block_state(&pos, state, BlockFlags::FORCE_STATE);
        assert_eq!(world.get_block_state_id(&pos), state);
    }
    let mut tag = NbtCompound::new();
    tag.put_string("LootTable", "minecraft:empty".into());
    assert_eq!(world.load_block_entity_nbt(position, &tag), Some(true));
    stage("placed protected and ordinary containers")?;

    // Construct the same native Player and ClientPlatform used by the
    // server's simulated-player admission path. This does not need a
    // running network/tick loop to test the synchronous block-break hook.
    let player = Arc::new(Player::new(
        Arc::new(ClientPlatform::SimulatedPlayer(
            SimulatedPlayerClient::default(),
        )),
        GameProfile {
            id: uuid::Uuid::new_v4(),
            name: "LootrFixture".into(),
            properties: Arc::new(Vec::new()).into(),
            profile_actions: None,
        },
        PlayerConfig::default(),
        &world,
        GameMode::Survival,
    ));
    player.get_entity().set_pos(Vector3::new(8.5, 100.0, 6.5));
    let break_block = |pos: &BlockPos| {
        world
            .break_block(
                pos,
                Some(&player),
                BlockFlags::NOTIFY_ALL | BlockFlags::SKIP_DROPS,
            )
            .is_some()
    };
    // Control: an ordinary empty Lootr chest can be broken regardless of
    // the protected-container policy.
    assert!(break_block(&ordinary));
    stage("ordinary break passed")?;
    assert_eq!(
        world.get_block_state_id(&ordinary),
        Block::AIR.default_state.id
    );
    assert_eq!(break_block(&position), allowed);
    if allowed {
        assert_eq!(
            world.get_block_state_id(&position),
            Block::AIR.default_state.id
        );
    } else {
        assert_eq!(world.get_block_state_id(&position), state);
        assert_eq!(
            world
                .get_block_entity_nbt(&position)
                .and_then(|nbt| { nbt.get_string("LootTable").map(str::to_owned) })
                .as_deref(),
            Some("minecraft:empty")
        );
    }
    drop(player);
    stage("protected break assertion passed")?;
    // Cancel the server stop token before waiting for its registered tasks,
    // including the content host's shutdown watcher.
    server.stop();
    server.shutdown().await;
    stage("complete")?;
    Ok(())
}
