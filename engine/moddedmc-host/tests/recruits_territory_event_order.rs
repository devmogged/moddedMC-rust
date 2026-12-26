//! Exercise both event voters on a real loaded block without loading a native mod.
use pumpkin_config::{AdvancedConfiguration, BasicConfiguration, TelemetryConfig};
use pumpkin_core::{
    data::VanillaData,
    entity::EntityBase,
    plugin::{
        BoxFuture, EventPriority, EventRwHandler,
        api::events::entity::entity_explode::EntityExplodeEvent,
    },
    server::Server,
    world::{
        World,
        explosion::{ExplosionInteraction, install_explosion_start_permission},
    },
};
use pumpkin_data::Block;
use pumpkin_util::{
    math::{position::BlockPos, vector3::Vector3},
    world_seed::Seed,
};
use pumpkin_world::{chunk::ChunkData, world::BlockFlags};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::Duration,
};

static POLICY_CALLED: AtomicUsize = AtomicUsize::new(0);
static POLICY_ALLOWS: AtomicBool = AtomicBool::new(false);

fn policy(_: &World, _: Vector3<f64>, direct: Option<&dyn EntityBase>) -> bool {
    assert!(
        direct.is_none(),
        "the fixture uses the native source-free entry"
    );
    POLICY_CALLED.fetch_add(1, Ordering::SeqCst);
    POLICY_ALLOWS.load(Ordering::SeqCst)
}

#[derive(Default)]
struct Observer {
    veto: AtomicBool,
    visits: AtomicUsize,
}

impl EventRwHandler<EntityExplodeEvent> for Observer {
    fn handle<'a>(
        &'a self,
        _: &'a Arc<Server>,
        event: &'a mut EntityExplodeEvent,
    ) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            self.visits.fetch_add(1, Ordering::SeqCst);
            if self.veto.load(Ordering::SeqCst) {
                event.cancelled = true;
            }
        })
    }
}

struct Plot<'a> {
    world: &'a Arc<World>,
    pos: BlockPos,
}

impl Plot<'_> {
    fn try_event(&self, changed: bool) {
        let glass = Block::GLASS.default_state.id;
        self.world
            .set_block_state(&self.pos, glass, BlockFlags::empty());
        assert_eq!(
            self.world.get_block_state_id_if_loaded(&self.pos),
            Some(glass)
        );
        self.world.explode(
            Vector3::new(8.5, 160.5, 8.5),
            2.0,
            ExplosionInteraction::Block,
        );
        let expected = if changed {
            Block::AIR.default_state.id
        } else {
            glass
        };
        assert_eq!(
            self.world.get_block_state_id_if_loaded(&self.pos),
            Some(expected)
        );
    }
}

// A fresh process makes the one-time subscription and the server's relative paths private.
#[test]
fn native_event_preserves_plugin_veto_and_no_subscriber_behavior() -> std::io::Result<()> {
    let temp = tempfile::tempdir()?;
    let out = std::process::Command::new(std::env::current_exe()?)
        .args([
            "--ignored",
            "--exact",
            "territory_admission_child",
            "--nocapture",
        ])
        .current_dir(temp.path())
        .output()?;
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success()
            && stdout.contains("territory_admission_child")
            && stdout.contains("1 passed; 0 failed;"),
        "{stdout}\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "runs once in the ordinary parent test's isolated process"]
async fn territory_admission_child() -> Result<(), Box<dyn std::error::Error>> {
    let root = std::env::current_dir()?;
    let mut advanced = AdvancedConfiguration::default();
    advanced.networking.bedrock.online_mode = false;
    let server = Server::new(
        BasicConfiguration {
            default_level_name: root.join("world").to_string_lossy().into_owned(),
            seed: Seed(2707),
            allow_nether: false,
            allow_end: false,
            allow_chat_reports: false,
            ..BasicConfiguration::default()
        },
        advanced,
        TelemetryConfig::default(),
        VanillaData::default(),
        vec![],
    )
    .await?;
    let world = server
        .worlds
        .load()
        .first()
        .cloned()
        .ok_or("missing Overworld")?;
    let pos = BlockPos::new(8, 160, 8);
    let chunk = pos.chunk_position();
    world
        .level
        .write_chunk_durable(chunk, ChunkData::empty_sync(chunk.x, chunk.y))
        .await?;
    world.level.ensure_chunk_system_started();
    let ticket = world.chunk_load_ticket(chunk, false);
    tokio::time::timeout(
        Duration::from_secs(90),
        world.level.get_or_fetch_chunk(chunk, |_| ()),
    )
    .await?;
    let plot = Plot { world: &world, pos };
    plot.try_event(true);
    let observer = Arc::new(Observer::default());
    server
        .plugin_manager
        .register_blocking::<EntityExplodeEvent, Observer>(
            Arc::clone(&observer),
            EventPriority::Normal,
            Some(String::from("territory-test-observer")),
        );
    observer.veto.store(true, Ordering::SeqCst);
    plot.try_event(false);
    assert_eq!(observer.visits.load(Ordering::SeqCst), 1);
    assert!(install_explosion_start_permission(policy));
    plot.try_event(false);
    assert_eq!(observer.visits.load(Ordering::SeqCst), 2);
    assert_eq!(POLICY_CALLED.load(Ordering::SeqCst), 0);
    observer.veto.store(false, Ordering::SeqCst);
    plot.try_event(false);
    assert_eq!(observer.visits.load(Ordering::SeqCst), 3);
    assert_eq!(POLICY_CALLED.load(Ordering::SeqCst), 1);
    POLICY_ALLOWS.store(true, Ordering::SeqCst);
    plot.try_event(true);
    assert_eq!(observer.visits.load(Ordering::SeqCst), 4);
    assert_eq!(POLICY_CALLED.load(Ordering::SeqCst), 2);
    drop(ticket);
    server.shutdown().await;
    Ok(())
}
