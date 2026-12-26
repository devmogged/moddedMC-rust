//! An isolated registry and a real ticketed source exercise the public archive-drop call.
use super::*;
use pumpkin_config::{AdvancedConfiguration, BasicConfiguration, TelemetryConfig};
use pumpkin_core::{data::VanillaData, server::Server, world::BlockFlags};
use pumpkin_data::{
    Block,
    content::{BlockDefinition, Registry, StateDefinition, StatePredicates},
};
use pumpkin_nbt::compound::NbtCompound;
use pumpkin_util::world_seed::Seed;
use std::{cell::RefCell, path::Path, sync::Arc};

thread_local! { static PHASE: RefCell<String> = const { RefCell::new(String::new()) }; }

pub(super) fn phase(step: &str) {
    PHASE.with_borrow_mut(|value| step.clone_into(value));
}

pub(super) fn rejected(reason: &impl std::fmt::Debug) {
    PHASE.with_borrow_mut(|value| *value = format!("durable archive decision: {reason:?}"));
}

fn last_phase() -> String {
    PHASE.with_borrow(Clone::clone)
}

#[test]
fn guarded_archive_drops_require_the_live_source_and_exact_archive() -> std::io::Result<()> {
    let name = concat!(module_path!(), "::guarded_archive_drops_child");
    // libtest excludes the crate name from test paths.
    let child_name = name.split_once("::").map_or(name, |(_, local)| local);
    let temp = tempfile::tempdir()?;
    let child = std::process::Command::new(std::env::current_exe()?)
        .args(["--ignored", "--exact", child_name, "--nocapture"])
        .current_dir(temp.path())
        .output()?;
    let stdout = String::from_utf8_lossy(&child.stdout);
    assert!(
        child.status.success()
            && stdout.contains(&format!("test {child_name} ... ok"))
            && stdout.contains("test result: ok. 1 passed; 0 failed;"),
        "{stdout}\n{}",
        String::from_utf8_lossy(&child.stderr)
    );
    Ok(())
}

#[expect(
    clippy::unwrap_used,
    reason = "the fixture registers exactly one named block"
)]
fn register(root: &Path, kind: &str) -> std::io::Result<BlockStateId> {
    let definition = BlockDefinition {
        name: kind.into(),
        display_name: "Drop source".into(),
        entity: Some(kind.into()),
        lazy_entity: false,
        item_carrier: &Item::STONE,
        item_alias: None,
        item_components: vec![],
        material: None,
        fire: None,
        experience: None,
        states: vec![StateDefinition {
            properties: std::sync::Arc::default(),
            physical: Block::STONE.default_state,
            luminance: None,
            face_support: None,
            connections: None,
            water_fill: None,
            random_ticks: false,
            carrier: Block::NOTE_BLOCK.default_state.id,
            carrier_replacement: None,
            predicates: StatePredicates::default(),
            shape: vec![],
        }],
    };
    let registry = Registry::open(&root.join("registry.dat"), &[definition], &[])?;
    let state = registry.block(kind).unwrap().default_state.id;
    registry.install()?;
    Ok(state)
}

struct Source<'a> {
    world: &'a World,
    pos: BlockPos,
    state: BlockStateId,
}

impl Source<'_> {
    fn call(
        &self,
        incarnation: u64,
        expected: &[u8],
        stacks: &[Str],
        origin: [f64; 3],
        edit: &abi::OutputArchiveEdit,
    ) -> bool {
        let guard = abi::OutputCellGuard {
            position: abi::Pos {
                x: self.pos.0.x,
                y: self.pos.0.y,
                z: self.pos.0.z,
            },
            state: self.state.as_u32(),
            incarnation,
            expected: Str::new(expected),
        };
        phase("argument and source descriptor");
        // SAFETY: all handles, descriptors and byte slices outlive this synchronous call.
        unsafe {
            (TABLE.spawn)(
                std::ptr::from_ref(self.world).cast(),
                abi::Vec3(origin),
                stacks.as_ptr(),
                stacks.len(),
                edit,
                &raw const guard,
            )
        }
    }

    /// The ticketed chunk writer periodically owns the native entity checkpoint.
    /// This block-source call's first try-lock refusal is before admission.
    /// Wait for the actual gate and retry only that known untouched refusal.
    async fn admitted_call(
        &self,
        incarnation: u64,
        expected: &[u8],
        stacks: &[Str],
        origin: [f64; 3],
        edit: &abi::OutputArchiveEdit,
    ) -> std::io::Result<bool> {
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(10);
        let path = saved_data::world_save_path(self.world);
        let image = || {
            let exists = path.exists();
            let data = exists
                .then(|| saved_data::pickup_archive_image(&path, "fixture:drop_claim"))
                .flatten();
            (exists, data, self.world.content_entity_snapshot(&self.pos))
        };
        loop {
            let before = image();
            let result = self.call(incarnation, expected, stacks, origin, edit);
            if result || last_phase() != "entity checkpoint" {
                return Ok(result);
            }
            // No plan, durable claim or source mutation can precede this
            // refusal. Never retry after any actual decision phase.
            assert_eq!(image(), before, "pre-admission refusal changed custody");
            if tokio::time::Instant::now() >= deadline {
                return Err(std::io::Error::other(
                    "archive test entity checkpoint remained unavailable",
                ));
            }
            let gate = tokio::time::timeout_at(deadline, self.world.level.lock_entity_checkpoint())
                .await
                .map_err(|_| {
                    std::io::Error::other("archive test entity checkpoint remained unavailable")
                })?;
            drop(gate);
        }
    }
}

#[expect(
    clippy::unwrap_used,
    reason = "checks the actual registered source and publication"
)]
async fn exercise(source: &Source<'_>, incarnation: u64, nbt: &NbtCompound) -> std::io::Result<()> {
    let path = saved_data::world_save_path(source.world);
    let archive = abi::OutputArchiveEdit {
        key: 1,
        expected_present: false,
        expected: Str::EMPTY,
        replacement: Str::new(b"claimed"),
    };
    let next = abi::OutputArchiveEdit {
        expected_present: true,
        expected: Str::new(b"claimed"),
        replacement: Str::new(b"published"),
        ..archive
    };
    let diamonds = ItemStack::new(3, &Item::DIAMOND);
    let stack = Nbt::from(diamonds.to_nbt().unwrap()).write_canonical();
    let offer = [Str::new(&stack)];
    let bytes = Nbt::from(nbt.clone()).write_canonical();
    let mut stale = nbt.clone();
    stale.put_int("seed", 43);
    let stale = Nbt::from(stale).write_canonical();
    let origin = [1.5, 64.5, 2.5];
    assert!(
        !source
            .admitted_call(incarnation + 1, &bytes, &offer, origin, &archive)
            .await?
    );
    assert_eq!(last_phase(), "live source snapshot");
    assert!(
        !source
            .admitted_call(incarnation, &stale, &offer, origin, &archive)
            .await?
    );
    assert_eq!(last_phase(), "live source snapshot");
    assert!(
        !source
            .admitted_call(
                incarnation,
                &bytes,
                &offer,
                [160_001.5, 64.5, 2.5],
                &archive
            )
            .await?
    );
    assert_eq!(last_phase(), "loaded origin");
    assert!(!path.exists());
    assert!(
        source
            .admitted_call(incarnation, &bytes, &[], origin, &archive)
            .await?,
        "initial archive decision stopped at {}",
        last_phase()
    );
    let image = || saved_data::pickup_archive_image(&path, "fixture:drop_claim");
    assert_eq!(image().as_deref(), Some(b"claimed".as_slice()));
    assert!(
        !source
            .admitted_call(incarnation, &bytes, &offer, origin, &archive)
            .await?
    );
    assert!(
        last_phase().starts_with("durable archive decision:"),
        "repeated archive claim stopped at {}",
        last_phase()
    );
    // An occupied nonblocking checkpoint is a legitimate refusal, not a reason
    // to weaken the source check or retry a partially applied decision.
    let held = source.world.level.lock_entity_checkpoint().await;
    assert!(!source.call(incarnation, &bytes, &offer, origin, &next));
    assert_eq!(last_phase(), "entity checkpoint");
    assert_eq!(image().as_deref(), Some(b"claimed".as_slice()));
    drop(held);
    assert!(
        source
            .admitted_call(incarnation, &bytes, &offer, origin, &next)
            .await?,
        "valid nonempty drop stopped at {}",
        last_phase()
    );
    assert_eq!(image().as_deref(), Some(b"published".as_slice()));
    assert!(
        !source
            .admitted_call(incarnation, &bytes, &offer, origin, &next)
            .await?
    );
    assert!(last_phase().starts_with("durable archive decision:"));
    assert_eq!(image().as_deref(), Some(b"published".as_slice()));
    assert_eq!(
        source.world.content_entity_snapshot(&source.pos).unwrap().2,
        *nbt
    );
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "isolated registry, invoked by the ordinary parent test"]
#[expect(
    clippy::unwrap_used,
    reason = "the fixture checks the actual game world"
)]
async fn guarded_archive_drops_child() -> Result<(), Box<dyn std::error::Error>> {
    let root = std::env::current_dir()?;
    let state = register(&root, "fixture:drop_source")?;
    let mut advanced = AdvancedConfiguration::default();
    advanced.networking.bedrock.online_mode = false;
    let server = Server::new(
        BasicConfiguration {
            default_level_name: root.join("world").to_string_lossy().into_owned(),
            seed: Seed(3085),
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
    assert!(crate::native::SERVER.set(Arc::clone(&server)).is_ok());
    let world = server.worlds.load().first().cloned().unwrap();
    let pos = BlockPos::new(1, 64, 2);
    let chunk = pos.chunk_position();
    // Seed a quiet terrain chunk on disk; load it through the scheduler rather than
    // injecting a live map entry that no ticket owns.
    let terrain = pumpkin_world::chunk::ChunkData::empty_sync(chunk.x, chunk.y);
    world.level.write_chunk_durable(chunk, terrain).await?;
    world.level.ensure_chunk_system_started();
    let ticket = world.chunk_load_ticket(chunk, false);
    // Wait for a real loaded chunk before setting the actual custom block.
    tokio::time::timeout(
        std::time::Duration::from_secs(90),
        world.level.get_or_fetch_chunk(chunk, |_| ()),
    )
    .await?;
    world.set_block_state(&pos, state, BlockFlags::empty());
    let mut data = NbtCompound::new();
    data.put_int("seed", 42);
    assert_eq!(world.load_block_entity_nbt(pos, &data), Some(true));
    let (actual, incarnation, nbt) = world.content_entity_snapshot(&pos).unwrap();
    assert_eq!(actual, state);
    assert_eq!(nbt.get_int("seed"), Some(42));
    saved_data::register("fixture", vec![(1, "drop_claim".into())]);
    exercise(
        &Source {
            world: &world,
            pos,
            state,
        },
        incarnation,
        &nbt,
    )
    .await?;
    for _ in 0..2 {
        saved_data::publish_drops(&server).await;
    }
    let entities = world.level.get_entity_chunk_checked(chunk).await?;
    let records = entities.data.lock().unwrap().clone();
    assert_eq!(records.len(), 1);
    assert!(records[0].get_uuid("UUID").is_some());
    assert_eq!(
        records[0].get_compound("Item"),
        ItemStack::new(3, &Item::DIAMOND).to_nbt().as_ref()
    );
    drop(ticket);
    server.shutdown().await;
    Ok(())
}
