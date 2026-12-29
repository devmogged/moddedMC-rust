//! Guarded journaled actor publication and staged native spawn entry points.

use super::{
    Arc, BlockStateId, DropPlan, Edit, EntityBase, EntityRef, ItemStack, LiveCellStorage,
    NbtCompound, PublicationStorage, Str, Target, Transfer, TransferEdit, TransferOutcome, Uuid,
    World, WorldRef, abi, actor_block_edit, actor_item_source, commit_actor_decision,
    menu_checkpoint, parse_edits, publication, same, saved_data, spawn_from_player,
};

/// The actor is constructed privately; the journal owns its UUID until the
/// source is durable and the existing publication worker admits the record.
/// Commit exact physical slot edits and the durable actor publication together.
pub unsafe extern "C" fn spawn_player_journaled(
    settings: *const abi::NativeEntitySpawn,
    raw_player: EntityRef,
    slots: *const abi::PlayerSlotEdit,
    count: usize,
) -> bool {
    // SAFETY: the actor settings and player are borrowed during the call.
    let (Some(settings), Some(player)) = (
        unsafe { settings.as_ref() },
        (unsafe { crate::content::entity(raw_player) }).and_then(EntityBase::get_player),
    ) else {
        return false;
    };
    if !(1..=41).contains(&count)
        || slots.is_null()
        || crate::interaction::has_staged_hand_use(player)
    {
        return false;
    }
    // SAFETY: the caller supplies a readable array of the validated length.
    let Some(edits) = parse_edits(unsafe { std::slice::from_raw_parts(slots, count) }, true) else {
        return false;
    };
    let Some((world, _, output)) = prepare_journaled_actor(settings) else {
        return false;
    };
    spawn_from_player(&world, player, &edits, || Some(vec![output]), None, None).is_some()
}

#[allow(clippy::too_many_lines)]
pub unsafe extern "C" fn spawn_journaled(
    settings: *const abi::NativeEntitySpawn,
    player: EntityRef,
    slots: *const abi::PlayerSlotEdit,
    count: usize,
    archive: *const abi::OutputArchiveEdit,
    block: *const abi::ContentEntityEdit,
) -> bool {
    // SAFETY: all descriptors and handles are borrowed for the synchronous call.
    let Some(settings) = (unsafe { settings.as_ref() }) else {
        return false;
    };
    let Some((world, server, output)) = prepare_journaled_actor(settings) else {
        return false;
    };
    let path = saved_data::world_save_path(&world);
    if !player.is_null() && archive.is_null() && block.is_null() {
        if !(1..=37).contains(&count) || slots.is_null() {
            return false;
        }
        let (Some(player), Some(edits)) = (
            // SAFETY: the player handle is borrowed for this call.
            unsafe { crate::content::entity(player) }.and_then(EntityBase::get_player),
            // SAFETY: the caller borrows count entries for this call.
            parse_edits(unsafe { std::slice::from_raw_parts(slots, count) }, false),
        ) else {
            return false;
        };
        if edits.iter().any(|edit| {
            edit.expected.is_empty()
                || (!edit.replacement.is_empty()
                    && (edit.replacement.item_count >= edit.expected.item_count
                        || !same(
                            &edit.expected.copy_with_count(edit.replacement.item_count),
                            &edit.replacement,
                        )))
        }) {
            return false;
        }
        return !crate::interaction::has_staged_hand_use(player)
            && spawn_from_player(&world, player, &edits, || Some(vec![output]), None, None)
                .is_some();
    }
    if !player.is_null() || count != 0 || !slots.is_null() || archive.is_null() == block.is_null() {
        return false;
    }
    let Some(gate) = world.try_entity_checkpoint() else {
        return false;
    };
    let mut transfer = Transfer {
        id: Uuid::new_v4(),
        edits: vec![output],
    };
    let mut storage = menu_checkpoint::transfer::player::PlayerStorage(&server.player_data_storage);
    // SAFETY: exactly one non-null source descriptor is borrowed for this call.
    if let Some(archive) = unsafe { archive.as_ref() } {
        if !archive.expected_present
            || archive.expected.len == 0
            || archive.expected.len > abi::MAX_SAVED_DATA_BYTES
            || archive.expected.ptr.is_null()
            || archive.replacement.len > abi::MAX_SAVED_DATA_BYTES
            || (archive.replacement.len != 0 && archive.replacement.ptr.is_null())
        {
            return false;
        }
        let Some(key) = saved_data::transfer_key_name(archive.key) else {
            return false;
        };
        // SAFETY: validated bounded archive images are borrowed for this call.
        let (before, after) = unsafe {
            (
                archive.expected.bytes().to_vec(),
                archive.replacement.bytes().to_vec(),
            )
        };
        if before == after {
            return false;
        }
        transfer.edits.insert(
            0,
            TransferEdit {
                target: Target::Archive(key),
                before: Some(before),
                after: Some(after),
            },
        );
        let outcome = saved_data::commit_persisted_archive_transfer(
            &path,
            &transfer,
            &mut PublicationStorage {
                world: &world,
                server: &server,
                edits: &transfer.edits,
                inner: &mut storage,
            },
        );
        return match outcome {
            TransferOutcome::Rejected(_) => false,
            TransferOutcome::Applied => true,
            TransferOutcome::CommittedPending(_) => {
                saved_data::fail_stop("actor spawn requires recovery")
            }
        };
    }
    // SAFETY: the block descriptor is non-null and borrowed for this call.
    let Some(block) = (unsafe { block.as_ref() }).and_then(actor_block_edit) else {
        return false;
    };
    let Some(dimension) = menu_checkpoint::dimension_key(&world) else {
        return false;
    };
    let position = block.position;
    let pos = [position.0.x, position.0.y, position.0.z];
    let state = block.before.state;
    world
        .with_block_checkpoint(&gate, position, |cell| {
            let (mut storage, edit) = LiveCellStorage::prepare(
                &server,
                cell,
                dimension,
                pos,
                block.before,
                state,
                Some(block.after),
                storage,
            )?;
            transfer.edits.insert(0, edit?);
            let mut storage = PublicationStorage {
                world: &world,
                server: &server,
                edits: &transfer.edits,
                inner: &mut storage,
            };
            commit_actor_decision(&path, &transfer, &mut storage)
        })
        .is_some()
}

/// Take off one live mod-owned actor with the exact native terrain cells as
/// its only material source. No vanilla or content block entity is eligible.
pub unsafe extern "C" fn capture_terrain(
    raw_source: EntityRef,
    settings: *const abi::NativeEntitySpawn,
    cells: *const abi::NativeTerrainCell,
    count: usize,
    require_mob_griefing: bool,
) -> bool {
    use pumpkin_core::plugin::api::events::entity::entity_change_block::EntityChangeBlockEvent;

    if cells.is_null() || !(1..=abi::MAX_NATIVE_TERRAIN_CAPTURE_CELLS).contains(&count) {
        return false;
    }
    // SAFETY: the host call borrows three validated descriptors for its duration.
    let (Some(source), Some(settings), cells) = (unsafe {
        (
            crate::content::entity(raw_source),
            settings.as_ref(),
            std::slice::from_raw_parts(cells, count),
        )
    }) else {
        return false;
    };
    if !crate::content::in_world_tick(settings.world) {
        return false;
    }
    let Some(source_kind) = crate::mobs::registered_kind(source) else {
        return false;
    };
    if source_kind.split_once(':').map(|(namespace, _)| namespace)
        != crate::native_entity::kind_owner(settings.kind).map(|kind| {
            kind.split_once(':')
                .map_or(kind, |(namespace, _)| namespace)
        })
    {
        return false;
    }

    let Some((world, server, publication)) = prepare_journaled_actor_with_capture(settings, true)
    else {
        return false;
    };
    let actor = source.get_entity();
    if !actor.is_alive()
        || !Arc::ptr_eq(&world, &actor.world.load())
        || (require_mob_griefing && !world.level_info.load().game_rules.mob_griefing)
    {
        return false;
    }

    let origin = actor.block_pos.load();
    let mut plan = Vec::with_capacity(cells.len());
    for cell in cells {
        let position = crate::content::block_pos(cell.position);
        let Some(expected) = BlockStateId::from_runtime_id(cell.state) else {
            return false;
        };
        if !world.is_in_build_limit(position)
            || position.0.x.abs_diff(origin.0.x) > 32
            || position.0.z.abs_diff(origin.0.z) > 32
            || world.get_block_state_id_if_loaded(&position) != Some(expected)
            || !crate::lock(&world.worldborder).contains_block(position.0.x, position.0.z)
        {
            return false;
        }
        let Some(cell) = menu_checkpoint::transfer::block::terrain_capture_cell(position, expected)
        else {
            return false;
        };
        let event = server.plugin_manager.fire_blocking(
            &server,
            EntityChangeBlockEvent::new(actor.entity_id, position, "minecraft:air".to_owned()),
        );
        if event.cancelled {
            return false;
        }
        plan.push(cell);
    }
    let Some(gate) = world.try_entity_checkpoint() else {
        return false;
    };
    // Cell snapshots are checked again under the same fences used by
    // settlement. A protection callback must not invalidate the donor actor.
    if !actor.is_alive()
        || !Arc::ptr_eq(&world, &actor.world.load())
        || (require_mob_griefing && !world.level_info.load().game_rules.mob_griefing)
    {
        return false;
    }
    let Ok(changes) =
        menu_checkpoint::transfer::block::settle_terrain_capture(&world, &gate, &plan, publication)
    else {
        return false;
    };
    drop(gate);
    for change in changes {
        change.publish(&world);
    }
    true
}

/// Finish one already-paid terrain actor using actual vanilla item loot
/// tables for the stored states, resolved against the native landing world.
pub unsafe extern "C" fn settle_terrain_loot(
    raw: WorldRef,
    raw_actor: EntityRef,
    uuid: *const [u8; 16],
    expected: Str,
    cells: *const abi::NativeTerrainCell,
    count: usize,
) -> bool {
    if !crate::content::in_world_tick(raw)
        || expected.len == 0
        || expected.len > abi::MAX_ENTITY_DATA_BYTES
        || expected.ptr.is_null()
        || count > abi::MAX_NATIVE_TERRAIN_CAPTURE_CELLS
        || (count != 0 && cells.is_null())
    {
        return false;
    }
    // SAFETY: native_actor_source checks the borrowed live actor, source UUID and world.
    let Some((world, actor)) = (unsafe { actor_item_source(raw, raw_actor, uuid) }) else {
        return false;
    };
    let cells = if count == 0 {
        &[]
    } else {
        // SAFETY: the bounded cell descriptors are borrowed for this call.
        unsafe { std::slice::from_raw_parts(cells, count) }
    };
    let origin = actor.block_pos.load();
    let plan = cells
        .iter()
        .map(|entry| {
            let position = crate::content::block_pos(entry.position);
            let state = BlockStateId::from_runtime_id(entry.state)?;
            menu_checkpoint::transfer::block::terrain_capture_cell(position, state)?;
            (position.0.x.abs_diff(origin.0.x) <= 32
                && position.0.z.abs_diff(origin.0.z) <= 32
                && world.get_block_state_id_if_loaded(&position).is_some()
                && crate::lock(&world.worldborder).contains_block(position.0.x, position.0.z))
            .then_some((position, state))
        })
        .collect::<Option<Vec<_>>>();
    // SAFETY: the validated exact payload remains borrowed for the call.
    let expected = unsafe { expected.bytes() };
    plan.is_some_and(|plan| crate::entities::journal_terrain_loot(world, actor, expected, &plan))
}

pub(super) type PreparedActorPublication = (
    std::sync::Arc<World>,
    std::sync::Arc<pumpkin_core::server::Server>,
    TransferEdit,
);

pub(super) fn prepare_journaled_actor(
    settings: &abi::NativeEntitySpawn,
) -> Option<PreparedActorPublication> {
    prepare_journaled_actor_with_capture(settings, false)
}

fn prepare_journaled_actor_with_capture(
    settings: &abi::NativeEntitySpawn,
    capture: bool,
) -> Option<PreparedActorPublication> {
    if settings.data.len == 0 || saved_data::external_checkpoint().is_some() {
        return None;
    }
    let (world, carrier) = crate::native_entity::prepare_spawn(settings)?;
    if capture {
        crate::native_entity::mark_terrain_capture(&carrier.entity);
    }
    let server = world.server.upgrade()?;
    if server
        .plugin_manager
        .has_handlers::<pumpkin_core::plugin::api::events::entity::entity_spawn::EntitySpawnEvent>()
    {
        return None;
    }
    let dimension = menu_checkpoint::dimension_key(&world)?;
    let mut record = NbtCompound::new();
    carrier.write_nbt(&mut record);
    record.put_bool(pumpkin_core::world::DURABLE_ENTITY_MARKER, true);
    Some((world, server, publication(&DropPlan { dimension, record })?))
}

pub static STAGED_ACTOR_SPAWN: abi::StagedActorSpawnV1Debit = abi::StagedActorSpawnV1Debit {
    base: abi::StagedActorSpawnV1 {
        size: size_of::<abi::StagedActorSpawnV1Debit>(),
        compare_spawn: compare_staged_actor_spawn,
    },
    debit_spawn: debit_staged_actor_spawn,
};

unsafe extern "C" fn debit_staged_actor_spawn(
    settings: *const abi::NativeEntitySpawn,
    player: EntityRef,
    stack: abi::StackRef,
    expected: Str,
) -> bool {
    // SAFETY: both handles are borrowed from the active item-use callback.
    let (Some(settings), Some(player)) = (
        unsafe { settings.as_ref() },
        unsafe { crate::content::entity(player) }.and_then(EntityBase::get_player),
    ) else {
        return false;
    };
    let Some(hands) = crate::interaction::transaction_item_hands(player) else {
        return false;
    };
    let (Some(slot), Some(expected)) = (
        hands.active_slot(stack),
        crate::stacks::read_exact_stack(expected).filter(|stack| !stack.is_empty()),
    ) else {
        return false;
    };
    let replacement = if player.is_creative() {
        expected.clone()
    } else if expected.item_count == 1 {
        ItemStack::EMPTY.clone()
    } else {
        expected.copy_with_count(expected.item_count - 1)
    };
    let Some((world, _, output)) = prepare_journaled_actor(settings) else {
        return false;
    };
    let item = expected.item.id;
    if spawn_from_player(
        &world,
        player,
        &[Edit {
            slot,
            expected,
            replacement,
        }],
        || Some(vec![output]),
        Some(hands),
        None,
    )
    .is_none()
    {
        return false;
    }
    player.increment_stat(
        pumpkin_data::statistic::StatisticCategory::Used,
        i32::from(item),
        1,
    );
    true
}

pub static STAGED_ACTOR_PAIR: abi::StagedActorSpawnV2 = abi::StagedActorSpawnV2 {
    size: size_of::<abi::StagedActorSpawnV2>(),
    compare_spawn_pair: compare_staged_actor_pair,
};

pub(super) fn staged_spawn_edit(
    slot: usize,
    expected: Str,
    replacement: Str,
    creative: bool,
    allow_durability_outcomes: bool,
) -> Option<Edit> {
    let expected = crate::stacks::read_exact_stack(expected)?;
    if allow_durability_outcomes && replacement.len == 0 && !creative {
        return (expected.item_count == 1 && expected.next_damage_will_break()).then_some(Edit {
            slot,
            expected,
            replacement: ItemStack::EMPTY.clone(),
        });
    }
    let replacement = crate::stacks::read_exact_stack(replacement)?;
    (expected.item == replacement.item
        && expected.item_count == replacement.item_count
        && replacement.item_count <= replacement.get_max_stack_size()
        && (creative || allow_durability_outcomes || !same(&expected, &replacement)))
    .then_some(Edit {
        slot,
        expected,
        replacement,
    })
}

unsafe extern "C" fn compare_staged_actor_spawn(
    settings: *const abi::NativeEntitySpawn,
    player: EntityRef,
    stack: abi::StackRef,
    expected: Str,
    replacement: Str,
) -> bool {
    // SAFETY: the descriptors and player are borrowed during this call.
    let (Some(settings), Some(player)) = (
        unsafe { settings.as_ref() },
        unsafe { crate::content::entity(player) }.and_then(EntityBase::get_player),
    ) else {
        return false;
    };
    let Some(hands) = crate::interaction::transaction_item_hands(player) else {
        return false;
    };
    let Some(edit) = hands.active_slot(stack).and_then(|slot| {
        staged_spawn_edit(slot, expected, replacement, player.is_creative(), false)
    }) else {
        return false;
    };
    let Some((world, _, output)) = prepare_journaled_actor(settings) else {
        return false;
    };
    spawn_from_player(
        &world,
        player,
        &[edit],
        || Some(vec![output]),
        Some(hands),
        None,
    )
    .is_some()
}

unsafe extern "C" fn compare_staged_actor_pair(
    settings: *const [abi::NativeEntitySpawn; 2],
    player: EntityRef,
    stack: abi::StackRef,
    expected: Str,
    replacement: Str,
) -> bool {
    // SAFETY: both spawn descriptors and the player handle are borrowed during the call.
    let (Some([source, sister]), Some(player)) = (
        unsafe { settings.as_ref() },
        unsafe { crate::content::entity(player) }.and_then(EntityBase::get_player),
    ) else {
        return false;
    };
    if source.uuid == sister.uuid {
        return false;
    }
    let Some(hands) = crate::interaction::transaction_item_hands(player) else {
        return false;
    };
    let Some(edit) = hands.active_slot(stack).and_then(|slot| {
        staged_spawn_edit(slot, expected, replacement, player.is_creative(), true)
    }) else {
        return false;
    };
    let (Some((world, server, first)), Some((destination, destination_server, second))) = (
        prepare_journaled_actor(source),
        prepare_journaled_actor(sister),
    ) else {
        return false;
    };
    if !std::sync::Arc::ptr_eq(&server, &destination_server)
        || world.level.level_folder.root_folder != destination.level.level_folder.root_folder
    {
        return false;
    }
    spawn_from_player(
        &world,
        player,
        &[edit],
        || Some(vec![first, second]),
        Some(hands),
        None,
    )
    .is_some()
}
