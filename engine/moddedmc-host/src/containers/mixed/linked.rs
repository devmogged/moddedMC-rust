//! One journal decision across inventory endpoints in different dimensions.
use super::{
    NativeDelta, ResolvedSlot, commit_item_edits, resolve, settle_content_cell, stack_or_empty,
};
use crate::{
    content::{block_owner, block_pos, world},
    menu_checkpoint::{
        dimension_key,
        transfer::{
            Edit, SplitContentStorage, Storage,
            block::{
                BlockStorage, ContentEntitySettlement, MixedDestination, decode_guard,
                decode_participant, with_fenced_destination,
            },
        },
    },
    saved_data,
    stacks::read_exact_stack,
};
use moddedmc_api::abi::{self, Str, WorldRef};
use pumpkin_core::{server::Server, world::World};
use pumpkin_data::item_stack::ItemStack;
use pumpkin_inventory::inventory::Inventory;
use std::sync::Arc;

mod actions;
mod overflow;
pub use actions::{LINKED_ITEM_ACTIONS, LINKED_ITEM_ACTIONS_V2};
pub use overflow::TABLE as LINKED_OVERFLOW_DEBIT;
pub(super) use overflow::contact as provider_contact;

pub static LINKED_ITEM_TRANSFER: abi::LinkedItemTransferV1 = abi::LinkedItemTransferV1 {
    size: size_of::<abi::LinkedItemTransferV1>(),
    compare,
};

pub static LINKED_ITEM_TRANSFER_V2: abi::LinkedItemTransferV2 = abi::LinkedItemTransferV2 {
    base: abi::LinkedItemTransferV1 {
        size: size_of::<abi::LinkedItemTransferV2>(),
        compare,
    },
    compare_guarded_content,
};

enum End {
    Native(ResolvedSlot, ItemStack),
    Content(ContentEntitySettlement),
}

impl End {
    fn decode(
        world: &World,
        slot: Option<&abi::LinkedItemSlot>,
        cell: Option<&abi::ContentEntityEdit>,
    ) -> Option<Self> {
        match (slot, cell) {
            (Some(slot), None) => {
                let expected = stack_or_empty(slot.expected)?;
                let port = resolve(
                    world,
                    block_pos(slot.position),
                    slot.state,
                    slot.face,
                    slot.slot,
                    3,
                )?;
                Some(Self::Native(port, expected))
            }
            (None, Some(cell)) => Some(Self::Content(decode_participant(cell)?)),
            _ => None,
        }
    }

    fn ticks(&self) -> bool {
        matches!(self, Self::Native(port, _) if port.cell().ticks)
    }

    fn inventory(&self) -> Option<Arc<dyn Inventory>> {
        match self {
            Self::Native(port, _) => Some(port.handler.container.clone()),
            Self::Content(_) => None,
        }
    }

    fn settle(
        self,
        world: &World,
        server: &Server,
        gate: &tokio::sync::MutexGuard<'_, ()>,
        delta: NativeDelta<'_>,
        other: &mut dyn Storage,
        commit: impl FnOnce(Edit, &mut dyn Storage) -> bool,
    ) -> bool {
        match self {
            Self::Native(port, expected) => {
                port.with_checkpoint(world, server, gate, &expected, delta, other, commit)
            }
            Self::Content(cell) => settle_content_cell(world, server, gate, cell, other, commit),
        }
    }
}

pub fn shared_server(source: &World, destination: &World) -> Option<Arc<Server>> {
    let (Some(server), Some(other), Some(from), Some(to)) = (
        source.server.upgrade(),
        destination.server.upgrade(),
        dimension_key(source),
        dimension_key(destination),
    ) else {
        return None;
    };
    if (from == to && !std::ptr::eq(source, destination))
        || !Arc::ptr_eq(&server, &other)
        || source.level.level_folder.root_folder != destination.level.level_folder.root_folder
        || server.stop_token.is_cancelled()
        || saved_data::external_checkpoint().is_some()
    {
        return None;
    }
    let loaded = server.worlds.load();
    if ![source, destination].iter().all(|world| {
        !world.level.cancel_token.is_cancelled()
            && loaded
                .iter()
                .any(|live| std::ptr::eq(live.as_ref(), *world))
    }) {
        return None;
    }
    Some(server)
}

unsafe extern "C" fn compare(
    source: WorldRef,
    debit: *const abi::LinkedItemSlot,
    source_cell: *const abi::ContentEntityEdit,
    destination: WorldRef,
    credit: *const abi::LinkedItemSlot,
    destination_cell: *const abi::ContentEntityEdit,
    moved: Str,
) -> bool {
    // SAFETY: the caller lends the loaded worlds and each non-null descriptor for this call.
    let (Some(source), Some(destination), debit, source_cell, credit, destination_cell) = (unsafe {
        (
            world(source),
            world(destination),
            debit.as_ref(),
            source_cell.as_ref(),
            credit.as_ref(),
            destination_cell.as_ref(),
        )
    }) else {
        return false;
    };
    let Some(server) = shared_server(source, destination) else {
        return false;
    };
    if std::ptr::eq(source, destination)
        || !crate::content::hopper_snapshots::admits_linked_payer(
            source,
            debit,
            destination,
            credit,
            moved,
        )
    {
        return false;
    }
    let Some(moved) = read_exact_stack(moved).filter(|item| !item.is_empty()) else {
        return false;
    };
    let (Some(debit), Some(credit)) = (
        End::decode(source, debit, source_cell),
        End::decode(destination, credit, destination_cell),
    ) else {
        return false;
    };
    settle(&server, source, debit, destination, credit, &moved).unwrap_or(false)
}

fn settle(
    server: &Server,
    source: &World,
    debit: End,
    destination: &World,
    credit: End,
    moved: &ItemStack,
) -> Option<bool> {
    let notify = [debit.inventory(), credit.inventory()];
    let applied = {
        // Never wait for the opposite direction. A busy world rejects the
        // whole move before either inventory is published.
        let _source_ticks = if debit.ticks() {
            Some(source.try_block_entity_tick_checkpoint()?)
        } else {
            None
        };
        let _destination_ticks = if credit.ticks() {
            Some(destination.try_block_entity_tick_checkpoint()?)
        } else {
            None
        };
        let source_gate = source.try_entity_checkpoint()?;
        let destination_gate = destination.try_entity_checkpoint()?;
        let mut fallback = BlockStorage {
            server,
            root: &source.level.level_folder.root_folder,
        };
        debit.settle(
            source,
            server,
            &source_gate,
            NativeDelta::Extract(moved),
            &mut fallback,
            |debit, storage| {
                credit.settle(
                    destination,
                    server,
                    &destination_gate,
                    NativeDelta::Insert(moved),
                    storage,
                    |credit, storage| commit_item_edits(source, vec![debit, credit], storage),
                )
            },
        )
    };
    if applied {
        for inventory in notify.into_iter().flatten() {
            inventory.mark_dirty();
        }
    }
    Some(applied)
}

const fn guarded_count(source: usize, destination: usize) -> bool {
    source > 0
        && destination > 0
        && source.saturating_add(destination) <= abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS - 2
}

fn guarded_side_shape(cells: &[ContentEntitySettlement]) -> bool {
    let Some((endpoint, guards)) = cells.split_first() else {
        return false;
    };
    endpoint.expected.incarnation != 0
        && endpoint
            .expected
            .entity
            .as_ref()
            .is_some_and(|before| before != &endpoint.replacement)
        && !guards.is_empty()
        && guards.iter().all(|guard| {
            guard.expected.incarnation != 0
                && guard.expected.entity.as_ref() == Some(&guard.replacement)
        })
        && cells.iter().enumerate().all(|(index, cell)| {
            cells[..index]
                .iter()
                .all(|other| other.position != cell.position)
        })
}

fn guarded_side(
    endpoint: &abi::ContentEntityEdit,
    guards: &[abi::OutputCellGuard],
) -> Option<(&'static str, Vec<ContentEntitySettlement>)> {
    let endpoint = decode_participant(endpoint)?;
    let owner = block_owner(endpoint.expected.state.to_block())?;
    let mut cells = Vec::with_capacity(guards.len() + 1);
    cells.push(endpoint);
    for guard in guards {
        cells.push(decode_guard(guard)?);
    }
    (guarded_side_shape(&cells)
        && cells
            .iter()
            .all(|cell| block_owner(cell.expected.state.to_block()) == Some(owner)))
    .then_some((owner, cells))
}

unsafe extern "C" fn compare_guarded_content(
    source_raw: WorldRef,
    debit: *const abi::LinkedContentSide,
    destination_raw: WorldRef,
    credit: *const abi::LinkedContentSide,
    moved: Str,
) -> bool {
    // SAFETY: the caller lends both worlds and the initialized endpoint descriptors.
    let (Some(source), Some(debit), Some(destination), Some(credit)) = (unsafe {
        (
            world(source_raw),
            debit.as_ref(),
            world(destination_raw),
            credit.as_ref(),
        )
    }) else {
        return false;
    };
    if !guarded_count(debit.guard_count, credit.guard_count)
        || debit.guards.is_null()
        || credit.guards.is_null()
        || std::ptr::eq(source, destination)
        || !crate::content::hopper_snapshots::admits_linked_payer(
            source,
            None,
            destination,
            None,
            moved,
        )
        || read_exact_stack(moved).is_none_or(|item| item.is_empty())
    {
        return false;
    }
    // SAFETY: both borrowed arrays are non-null and have bounded counts.
    let (here, there) = unsafe {
        (
            std::slice::from_raw_parts(debit.guards, debit.guard_count),
            std::slice::from_raw_parts(credit.guards, credit.guard_count),
        )
    };
    let (Some((source_owner, debit)), Some((destination_owner, credit))) = (
        guarded_side(&debit.endpoint, here),
        guarded_side(&credit.endpoint, there),
    ) else {
        return false;
    };
    // Same registered owner is not enough: a foreign pure quote has no
    // owning tick authority. The currently executing side may debit or credit.
    let owns_source = debit
        .first()
        .is_some_and(|cell| crate::content::owns_block_in_tick(source_raw, cell.expected.state));
    let owns_destination = credit.first().is_some_and(|cell| {
        crate::content::owns_block_in_tick(destination_raw, cell.expected.state)
    });
    if source_owner != destination_owner || !(owns_source || owns_destination) {
        return false;
    }
    settle_guarded_content(source, &debit, destination, &credit)
}

/// Post-admission settlement. The public call validates registered ownership
/// and its active tick before reaching this private, fenced decision.
fn settle_guarded_content(
    source: &World,
    debit: &[ContentEntitySettlement],
    destination: &World,
    credit: &[ContentEntitySettlement],
) -> bool {
    if std::ptr::eq(source, destination) {
        return false;
    }
    let Some(_server) = shared_server(source, destination) else {
        return false;
    };
    // Do not wait for the opposite world or acquire another block checkpoint
    // in the same world. Each endpoint and its read-only guards share one pin.
    let (Some(source_gate), Some(destination_gate)) = (
        source.try_entity_checkpoint(),
        destination.try_entity_checkpoint(),
    ) else {
        return false;
    };
    with_fenced_destination(
        source,
        &source_gate,
        &[],
        MixedDestination::Entities(debit),
        |_, source_dimension, _, _, mut debit_edits, debit_storage| {
            with_fenced_destination(
                destination,
                &destination_gate,
                &[],
                MixedDestination::Entities(credit),
                |_, destination_dimension, _, _, credit_edits, credit_storage| {
                    if source_dimension == destination_dimension
                        || debit_edits.len() != 1
                        || credit_edits.len() != 1
                    {
                        return false;
                    }
                    debit_edits.extend(credit_edits);
                    commit_item_edits(
                        source,
                        debit_edits,
                        &mut SplitContentStorage {
                            local_dimension: source_dimension,
                            remote_dimension: destination_dimension,
                            local: debit_storage,
                            remote: credit_storage,
                        },
                    )
                },
            )
            .is_some_and(|(paid, changes)| {
                debug_assert!(changes.is_empty());
                paid
            })
        },
    )
    .is_some_and(|(paid, changes)| {
        debug_assert!(changes.is_empty());
        paid
    })
}

#[cfg(test)]
mod guarded_content_tests {
    use super::*;
    use pumpkin_core::world::BlockCellSnapshot;
    use pumpkin_data::BlockStateId;
    use pumpkin_nbt::compound::NbtCompound;
    use pumpkin_util::math::position::BlockPos;

    fn cell(x: i32, before: i32, after: i32) -> ContentEntitySettlement {
        // Structural admission only; no runtime registration or live debit.
        let image = |value| {
            let mut nbt = NbtCompound::new();
            nbt.put_int("test_value", value);
            nbt
        };
        ContentEntitySettlement {
            position: BlockPos::new(x, 70, 0),
            expected: BlockCellSnapshot {
                state: BlockStateId::AIR,
                incarnation: 1,
                entity: Some(image(before)),
            },
            replacement: image(after),
        }
    }

    #[test]
    fn guarded_linked_content_bounds_both_route_sides() {
        assert!(guarded_count(1, 1));
        assert!(guarded_count(2, 4));
        assert!(!guarded_count(0, 1));
        assert!(!guarded_count(1, 0));
        assert!(!guarded_count(3, 4));
        assert!(!guarded_count(usize::MAX, 1));
    }

    #[test]
    fn guarded_linked_content_requires_one_changed_endpoint_and_distinct_unchanged_guards() {
        assert!(guarded_side_shape(&[cell(0, 1, 0), cell(1, 2, 2)]));
        assert!(!guarded_side_shape(&[cell(0, 1, 0)]));
        assert!(!guarded_side_shape(&[cell(0, 1, 1), cell(1, 2, 2)]));
        assert!(!guarded_side_shape(&[cell(0, 1, 0), cell(1, 2, 3)]));
        assert!(!guarded_side_shape(&[cell(0, 1, 0), cell(0, 2, 2)]));
        assert!(!guarded_side_shape(&[
            cell(0, 1, 0),
            cell(1, 2, 2),
            cell(1, 2, 2),
        ]));
        let mut stale = cell(1, 2, 2);
        stale.expected.incarnation = 0;
        assert!(!guarded_side_shape(&[cell(0, 1, 0), stale]));
    }
}

#[cfg(test)]
mod guarded_content_live_tests {
    use super::*;
    use crate::menu_checkpoint::transfer::{ReplayError, Target};
    use pumpkin_config::{AdvancedConfiguration, BasicConfiguration, TelemetryConfig};
    use pumpkin_core::{
        data::VanillaData,
        world::{BlockCellSnapshot, BlockFlags},
    };
    use pumpkin_data::{
        Block, BlockStateId,
        content::{BlockDefinition, Registry, StateDefinition, StatePredicates},
        item::Item,
    };
    use pumpkin_nbt::compound::NbtCompound;
    use pumpkin_util::{math::position::BlockPos, world_seed::Seed};

    #[test]
    fn guarded_linked_content_real_two_world_decision() -> std::io::Result<()> {
        // Registry installation and the server singleton are isolated, as in
        // the existing real archive-drop fixture.
        let name = concat!(module_path!(), "::guarded_linked_content_child");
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
        reason = "this fixture installs one real content block"
    )]
    fn register(root: &std::path::Path) -> std::io::Result<BlockStateId> {
        let kind = "fixture:route_cell";
        let definition = BlockDefinition {
            name: kind.into(),
            display_name: "Route cell".into(),
            entity: Some(kind.into()),
            lazy_entity: false,
            item_carrier: &Item::STONE,
            item_alias: None,
            item_components: vec![],
            material: None,
            fire: None,
            experience: None,
            states: vec![StateDefinition {
                properties: Arc::default(),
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

    #[expect(
        clippy::unwrap_used,
        reason = "the fixture requires the actual loaded preimage"
    )]
    fn quote(world: &World, position: BlockPos, after: Option<i32>) -> ContentEntitySettlement {
        let (state, incarnation, nbt) = world.content_entity_snapshot(&position).unwrap();
        let mut replacement = nbt.clone();
        if let Some(value) = after {
            replacement.put_int("test_value", value);
        }
        ContentEntitySettlement {
            position,
            expected: BlockCellSnapshot {
                state,
                incarnation,
                entity: Some(nbt),
            },
            replacement,
        }
    }

    #[expect(
        clippy::unwrap_used,
        reason = "the fixture changes real loaded custom fields"
    )]
    fn change(world: &World, cell: &ContentEntitySettlement, after: &NbtCompound) {
        assert!(world.compare_content_entity(
            &cell.position,
            cell.expected.state,
            cell.expected.incarnation,
            cell.expected.entity.as_ref().unwrap(),
            after,
        ));
    }

    fn unchanged(world: &World, cell: &ContentEntitySettlement) {
        assert_eq!(quote(world, cell.position, None).expected, cell.expected);
    }

    struct NoPending;

    impl Storage for NoPending {
        fn read(&mut self, _: &Target) -> Result<Option<Vec<u8>>, ReplayError> {
            Err(ReplayError::Unavailable)
        }
        fn apply(&mut self, _: &Edit) -> Result<(), ReplayError> {
            Err(ReplayError::Unavailable)
        }
    }

    // The fixture uses the private post-admission helper with real registered
    // cells, not a fabricated Host module/tick owner. The paid mod scenario
    // separately exercises public admission and actual item accounting.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    #[ignore = "isolated real registry, invoked by the ordinary parent test"]
    #[expect(
        clippy::unwrap_used,
        reason = "the real fixture must fail on missing world or cell"
    )]
    #[allow(
        clippy::too_many_lines,
        reason = "keep one real two-world decision and stale controls together"
    )]
    async fn guarded_linked_content_child() -> Result<(), Box<dyn std::error::Error>> {
        let root = std::env::current_dir()?;
        let state = register(&root)?;
        let mut advanced = AdvancedConfiguration::default();
        advanced.networking.bedrock.online_mode = false;
        advanced.update_checker.enabled = false;
        advanced.update_checker.notify_ops_on_join = false;
        let server = Server::new(
            BasicConfiguration {
                default_level_name: root.join("world").to_string_lossy().into_owned(),
                seed: Seed(3085),
                allow_nether: true,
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
        assert!(crate::native::SERVER.set(Arc::clone(&server)).is_ok());
        let worlds = server.worlds.load().iter().cloned().collect::<Vec<_>>();
        assert_eq!(worlds.len(), 2);
        let source = &worlds[0];
        let destination = &worlds[1];
        assert!(shared_server(source, destination).is_some());
        assert_ne!(dimension_key(source), dimension_key(destination));

        let endpoint = BlockPos::new(1, 64, 2);
        let route = BlockPos::new(2, 64, 2);
        let controller = BlockPos::new(3, 64, 2);
        let chunk = endpoint.chunk_position();
        let mut tickets = Vec::new();
        let mut loaded = Vec::new();
        let mut pauses = Vec::new();
        for world in &worlds {
            // Seed and activate the real chunk through its scheduler ticket.
            let terrain = pumpkin_world::chunk::ChunkData::empty_sync(chunk.x, chunk.y);
            world.level.write_chunk_durable(chunk, terrain).await?;
            assert!(!world.level.is_chunk_loaded(&chunk));
            let listener = world.level.chunk_listener.add_single_chunk_listener(chunk);
            world.level.ensure_chunk_system_started();
            tickets.push(world.chunk_load_ticket(chunk, false));
            let response =
                tokio::time::timeout(std::time::Duration::from_secs(90), listener).await?;
            loaded.push(response??);
        }
        for world in &worlds {
            pauses.push(
                tokio::time::timeout(
                    std::time::Duration::from_secs(90),
                    world.level.pause_periodic_entity_flush_for_test(),
                )
                .await?,
            );
            assert!(world.try_entity_checkpoint().is_some());
        }
        let place = |world: &Arc<World>, pos: BlockPos, value| {
            world.set_block_state(&pos, state, BlockFlags::empty());
            let mut data = NbtCompound::new();
            data.put_int("test_value", value);
            assert_eq!(world.load_block_entity_nbt(pos, &data), Some(true));
        };
        place(source, endpoint, 4);
        place(source, route, 101);
        place(destination, endpoint, 2);
        place(destination, route, 201);
        place(destination, controller, 202);

        let mut debit = [quote(source, endpoint, Some(3)), quote(source, route, None)];
        let credit = [
            quote(destination, endpoint, Some(3)),
            quote(destination, route, None),
            quote(destination, controller, None),
        ];
        assert!(guarded_side_shape(&debit));
        assert!(guarded_side_shape(&credit));
        let path = saved_data::world_save_path(source);
        let reject = |debit: &[ContentEntitySettlement], credit: &[ContentEntitySettlement]| {
            assert!(!settle_guarded_content(source, debit, destination, credit));
            unchanged(source, &debit[0]);
            unchanged(destination, &credit[0]);
            assert!(!path.exists(), "a refused route wrote a decision");
        };

        // A physical cut, then replacement at identical coordinates and NBT,
        // must both refuse the old route with neither endpoint changed.
        source.set_block_state(&route, BlockStateId::AIR, BlockFlags::empty());
        assert!(source.content_entity_snapshot(&route).is_none());
        reject(&debit, &credit);
        place(source, route, 101);
        let replaced = quote(source, route, None);
        assert_eq!(replaced.expected.state, debit[1].expected.state);
        assert_eq!(replaced.expected.entity, debit[1].expected.entity);
        assert_ne!(replaced.expected.incarnation, debit[1].expected.incarnation);
        reject(&debit, &credit);
        debit[1] = replaced;

        // Independently change each remote witness's full saved data without
        // changing its incarnation, then restore. Never fund from a stale card
        // or controller image even when both endpoint quotes still match.
        for guard in &credit[1..] {
            let mut changed = guard.replacement.clone();
            changed.put_int("test_value", 999);
            change(destination, guard, &changed);
            let current = quote(destination, guard.position, None);
            assert_eq!(current.expected.incarnation, guard.expected.incarnation);
            assert_ne!(current.expected.entity, guard.expected.entity);
            reject(&debit, &credit);
            change(destination, &current, &guard.replacement);
            unchanged(destination, guard);
        }
        let held = destination.try_entity_checkpoint().unwrap();
        reject(&debit, &credit);
        drop(held);

        assert!(settle_guarded_content(source, &debit, destination, &credit));
        assert!(path.exists());
        let decision_retired = std::fs::read(&path)?;
        for (world, cells) in [(source, debit.as_slice()), (destination, credit.as_slice())] {
            // Fetch directly from the chunk saver; do not snapshot or rewrite
            // the live chunk to manufacture the durable after-image.
            let saved = world.level.fetch_saved_chunk(chunk).await?.unwrap();
            assert_eq!(
                world
                    .level
                    .read_chunk_sync(&chunk, |actual| Arc::ptr_eq(actual, &saved)),
                Some(false)
            );
            let records = saved.pending_block_entities.lock().unwrap();
            for cell in cells {
                let actual = quote(world, cell.position, None);
                assert_eq!(actual.expected.incarnation, cell.expected.incarnation);
                assert_eq!(actual.expected.state, cell.expected.state);
                assert_eq!(actual.expected.entity.as_ref(), Some(&cell.replacement));
                let (_, relative) = cell.position.chunk_and_chunk_relative_position();
                assert_eq!(
                    saved.section.get_block_absolute_y(
                        relative.x as usize,
                        relative.y,
                        relative.z as usize,
                    ),
                    Some(cell.expected.state)
                );
                assert_eq!(records.get(&cell.position), Some(&cell.replacement));
            }
        }
        assert!(!settle_guarded_content(
            source,
            &debit,
            destination,
            &credit
        ));
        assert_eq!(std::fs::read(&path)?, decision_retired);
        assert_eq!(saved_data::recover_transfers(&path, &mut NoPending), Ok(()));
        for (world, active) in worlds.iter().zip(&loaded) {
            assert_eq!(
                world
                    .level
                    .read_chunk_sync(&chunk, |actual| Arc::ptr_eq(actual, active)),
                Some(true)
            );
        }
        drop(pauses);
        drop(loaded);
        drop(tickets);
        server.shutdown().await;
        Ok(())
    }
}
