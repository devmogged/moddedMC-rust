//! Future #617 admission-only integration fixture. Both entry points are deliberately ignored.
use pumpkin_config::{AdvancedConfiguration, BasicConfiguration, TelemetryConfig};
use pumpkin_core::{
    data::VanillaData,
    entity::{
        Entity, EntityBase,
        ai::goal::{Goal, defend_village_target::DefendVillageTargetGoal},
        passive::{
            iron_golem::IronGolemEntity,
            villager::{GossipType, VillagerEntity},
        },
        player::simulated_player::SimulatedPlayer,
    },
    server::Server,
    world::{BlockFlags, World},
};
use pumpkin_data::{Block, entity::EntityType};
use pumpkin_util::{
    Difficulty, GameMode,
    math::{position::BlockPos, vector3::Vector3},
    world_seed::Seed,
};
use std::{ffi::OsStr, sync::Arc, time::Duration};

const LIMIT: Duration = Duration::from_secs(90);
const CHILD: &str = "village_guardian_admission_child";
const COMPLETE: &str = "guardian admission fixture complete: 10 checks, no active target or tick";

type FixtureResult<T> = Result<T, Box<dyn std::error::Error>>;

/// Keep the ordinary test job compile-only for this future engine-pin witness.
#[test]
#[ignore = "opt-in native admission test after separate #617-inclusive pin qualification"]
#[expect(clippy::print_stdout, reason = "retain the isolated native receipt")]
fn future_village_guardian_admission() -> FixtureResult<()> {
    let temporary = tempfile::tempdir()?;
    let output = std::process::Command::new(std::env::current_exe()?)
        .args(["--ignored", "--exact", CHILD, "--nocapture"])
        .env("MODDEDMC_GUARDIAN_ADMISSION_CHILD", "1")
        .current_dir(temporary.path())
        .output()?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success()
            && stdout.contains("test result: ok. 1 passed; 0 failed;")
            && stdout.matches(COMPLETE).count() == 1,
        "{stdout}\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    println!("{stdout}");
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "isolated child invoked only by future_village_guardian_admission"]
#[expect(clippy::print_stdout, reason = "identify a completed native witness")]
async fn village_guardian_admission_child() -> FixtureResult<()> {
    assert_eq!(
        std::env::var_os("MODDEDMC_GUARDIAN_ADMISSION_CHILD").as_deref(),
        Some(OsStr::new("1"))
    );
    let root = std::env::current_dir()?;
    let mut advanced = AdvancedConfiguration::default();
    advanced.networking.bedrock.online_mode = false;
    advanced.update_checker.enabled = false;
    advanced.update_checker.notify_ops_on_join = false;
    let server = Server::new(
        BasicConfiguration {
            default_level_name: root.join("world").to_string_lossy().into_owned(),
            seed: Seed(617),
            allow_nether: false,
            allow_end: false,
            allow_chat_reports: false,
            ..BasicConfiguration::default()
        },
        advanced,
        TelemetryConfig {
            enabled: false,
            ..TelemetryConfig::default()
        },
        VanillaData::default(),
        vec![],
    )
    .await?;
    assert!(!server.telemetry_config.enabled);
    assert!(!server.advanced_config.update_checker.enabled);
    assert!(!server.advanced_config.update_checker.notify_ops_on_join);
    server.set_difficulty(Difficulty::Normal, true);
    assert_eq!(server.get_difficulty(), Difficulty::Normal);
    let world = server
        .worlds
        .load()
        .first()
        .cloned()
        .ok_or("missing world")?;
    let chunk = BlockPos::new(2, 300, 8).chunk_position();
    let terrain = pumpkin_world::chunk::ChunkData::empty_sync(chunk.x, chunk.y);
    world.level.write_chunk_durable(chunk, terrain).await?;
    world.level.ensure_chunk_system_started();
    let listener = world.level.chunk_listener.add_single_chunk_listener(chunk);
    let ticket = world.chunk_load_ticket(chunk, false);
    let response = tokio::time::timeout(LIMIT, listener).await?;
    let loaded = response??;
    assert_eq!(
        world
            .level
            .read_chunk_sync(&chunk, |actual| Arc::ptr_eq(actual, &loaded)),
        Some(true)
    );
    prepare_clear_pen(&world);

    let age = world.get_world_age();
    let (golem, villager) = spawn_native_pair(&world);
    let golem_health = golem.mob_entity.living_entity.health.load().to_bits();
    let villager_health = villager.mob_entity.living_entity.health.load().to_bits();
    assert!(f32::from_bits(golem_health) > 0.0);
    assert!(f32::from_bits(villager_health) > 0.0);
    fresh(&golem, false, "no players before admission");

    let nearby = Vector3::new(8.5, 300.0, 8.5);
    let player = tokio::time::timeout(
        LIMIT,
        server.spawn_simulated_player(&world, "guardian_probe", nearby, GameMode::Creative),
    )
    .await??;
    let player_health = player.player().living_entity.health.load().to_bits();
    assert!(f32::from_bits(player_health) > 0.0);
    exercise_player(&world, &golem, &villager, &player, nearby)?;
    assert_eq!(
        player.player().living_entity.health.load().to_bits(),
        player_health
    );
    tokio::time::timeout(LIMIT, player.disconnect()).await??;
    assert!(world.players.load().is_empty());
    fresh(&golem, false, "no players after disconnect");
    assert_eq!(
        golem.mob_entity.living_entity.health.load().to_bits(),
        golem_health
    );
    assert_eq!(
        villager.mob_entity.living_entity.health.load().to_bits(),
        villager_health
    );
    assert_eq!(world.get_world_age(), age);
    drop(ticket);
    tokio::time::timeout(LIMIT, server.shutdown()).await?;
    println!("{COMPLETE}");
    Ok(())
}

fn spawn_native_pair(world: &Arc<World>) -> (Arc<IronGolemEntity>, Arc<VillagerEntity>) {
    let golem = IronGolemEntity::new(Entity::new(
        Arc::clone(world),
        Vector3::new(2.5, 300.0, 8.5),
        &EntityType::IRON_GOLEM,
    ));
    let villager = VillagerEntity::new(Entity::new(
        Arc::clone(world),
        Vector3::new(5.5, 300.0, 8.5),
        &EntityType::VILLAGER,
    ));
    assert!(world.spawn_entity(golem.clone()));
    assert!(world.spawn_entity(villager.clone()));
    assert!(!golem.is_player_created());
    assert!(world.players.load().is_empty());
    let area = golem
        .get_entity()
        .bounding_box
        .load()
        .expand(10.0, 8.0, 10.0);
    let villagers = world.get_entities_of_type_at_box(&area, |ty| ty == &EntityType::VILLAGER);
    assert_eq!(villagers.len(), 1);
    assert_eq!(
        villagers[0].get_entity().entity_uuid,
        villager.get_entity().entity_uuid
    );
    (golem, villager)
}

/// All sight lines stay inside one genuinely loaded, unobstructed chunk.
fn prepare_clear_pen(world: &Arc<World>) {
    for x in 1..15 {
        for z in 6..11 {
            for y in 299..305 {
                let pos = BlockPos::new(x, y, z);
                let state = if y == 299 {
                    Block::STONE.default_state.id
                } else {
                    Block::AIR.default_state.id
                };
                world.set_block_state(&pos, state, BlockFlags::empty());
                assert_eq!(world.get_block_state_id_if_loaded(&pos), Some(state));
            }
        }
    }
}

fn witness_player(
    world: &World,
    golem: &IronGolemEntity,
    player: &SimulatedPlayer,
    mode: GameMode,
    pos: Vector3<f64>,
    nearby: bool,
) {
    assert!(player.is_connected());
    assert_eq!(player.gamemode(), mode);
    assert_eq!(player.position(), pos);
    assert_eq!(world.players.load().len(), 1);
    let uuid = player.player().get_entity().entity_uuid;
    assert!(
        world
            .get_player_by_uuid(uuid)
            .is_some_and(|present| Arc::ptr_eq(&present, player.player()))
    );
    let area = golem
        .get_entity()
        .bounding_box
        .load()
        .expand(10.0, 8.0, 10.0);
    let players = world.get_players_at_box(&area);
    assert_eq!(players.len(), usize::from(u8::from(nearby)));
    if nearby {
        assert_eq!(players[0].get_entity().entity_uuid, uuid);
    }
}

#[expect(clippy::print_stdout, reason = "retain each actual admission result")]
fn check(goal: &mut DefendVillageTargetGoal, golem: &IronGolemEntity, expected: bool, label: &str) {
    // Observe admission only. Never start this goal or advance any AI/world tick.
    assert_eq!(goal.can_start(golem), expected, "{label}");
    assert!(golem.mob_entity.get_target().is_none());
    assert!(
        !golem
            .mob_entity
            .target_selector
            .is_running::<DefendVillageTargetGoal>()
    );
    println!("guardian admission {label}: {expected}");
}

fn fresh(golem: &IronGolemEntity, expected: bool, label: &str) {
    check(
        DefendVillageTargetGoal::new().as_mut(),
        golem,
        expected,
        label,
    );
}

fn exercise_player(
    world: &World,
    golem: &IronGolemEntity,
    villager: &VillagerEntity,
    player: &SimulatedPlayer,
    nearby: Vector3<f64>,
) -> FixtureResult<()> {
    let uuid = player.player().get_entity().entity_uuid;
    assert!(!uuid.is_nil());
    // Authored reputation is a precondition, not an interaction/damage test.
    villager
        .gossips
        .lock()
        .map_err(|_| "fixture gossip lock poisoned")?
        .add(uuid, GossipType::MajorNegative, 20);
    assert_eq!(villager.get_player_reputation(player.player()), -100);

    witness_player(world, golem, player, GameMode::Creative, nearby, true);
    fresh(golem, false, "near creative");
    player.set_gamemode(GameMode::Spectator)?;
    witness_player(world, golem, player, GameMode::Spectator, nearby, true);
    fresh(golem, false, "near spectator");

    player.set_gamemode(GameMode::Survival)?;
    let far = Vector3::new(14.5, 300.0, 8.5);
    player.teleport_to(far)?;
    witness_player(world, golem, player, GameMode::Survival, far, false);
    fresh(golem, false, "survival outside scan");
    player.teleport_to(nearby)?;
    witness_player(world, golem, player, GameMode::Survival, nearby, true);
    villager
        .gossips
        .lock()
        .map_err(|_| "fixture gossip lock poisoned")?
        .remove(uuid, GossipType::MajorNegative, 1);
    assert_eq!(villager.get_player_reputation(player.player()), -95);
    fresh(golem, false, "near survival reputation above cutoff");
    villager
        .gossips
        .lock()
        .map_err(|_| "fixture gossip lock poisoned")?
        .add(uuid, GossipType::MajorNegative, 1);
    assert_eq!(villager.get_player_reputation(player.player()), -100);

    let mut previous = DefendVillageTargetGoal::new();
    check(previous.as_mut(), golem, true, "near eligible survival");
    // Preserve the existing weak potential_target fallback on the same goal,
    // even when a still-present survival player is now outside the scan.
    player.teleport_to(far)?;
    witness_player(world, golem, player, GameMode::Survival, far, false);
    check(
        previous.as_mut(),
        golem,
        true,
        "retained outside-scan preselection",
    );
    player.set_gamemode(GameMode::Creative)?;
    witness_player(world, golem, player, GameMode::Creative, far, false);
    check(previous.as_mut(), golem, false, "retained creative refusal");
    player.set_gamemode(GameMode::Spectator)?;
    witness_player(world, golem, player, GameMode::Spectator, far, false);
    check(
        previous.as_mut(),
        golem,
        false,
        "retained spectator refusal",
    );
    Ok(())
}
