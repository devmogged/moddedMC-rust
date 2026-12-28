//! Checkpointed entity discard and archive/actor/terrain drop settlement.

use std::ffi::c_void;

use moddedmc_api::abi::{self, Str, WorldRef};
use pumpkin_core::entity::Entity;
use pumpkin_nbt::{Nbt, compound::NbtCompound};

use crate::content::{entity, world};

use super::{DeathDropStorage, commit_journal_discard, death_drop_transfer, discard_drop_transfer};

#[derive(Default)]
struct DiscardPlan {
    replacement: Option<Vec<u8>>,
    stacks: Vec<Vec<u8>>,
    terrain_drops: Option<Vec<crate::menu_checkpoint::DropPlan>>,
    invalid: bool,
}

unsafe extern "C" fn collect_discard_plan(ctx: *mut c_void, key: u64, bytes: Str) {
    // SAFETY: the host provides this live synchronous sink context.
    let plan = unsafe { &mut *ctx.cast::<DiscardPlan>() };
    if key != 0
        || plan.replacement.is_some()
        || bytes.len > abi::MAX_SAVED_DATA_BYTES
        || (bytes.len != 0 && bytes.ptr.is_null())
    {
        plan.invalid = true;
        return;
    }
    // SAFETY: the bounded bytes are borrowed for the sink call.
    plan.replacement = Some(unsafe { bytes.bytes() }.to_vec());
}

unsafe extern "C" fn collect_discard_drop_plan(ctx: *mut c_void, key: u64, bytes: Str) {
    if key == 0 {
        // SAFETY: this sink uses the same live context as the archive-only sink.
        unsafe { collect_discard_plan(ctx, key, bytes) };
        return;
    }
    // SAFETY: the host owns the live synchronous sink context.
    let plan = unsafe { &mut *ctx.cast::<DiscardPlan>() };
    if plan.replacement.is_none()
        || key != plan.stacks.len() as u64 + 1
        || plan.stacks.len() >= abi::MAX_BLOCK_BREAK_DROPS
        || bytes.len == 0
        || bytes.len > abi::MAX_STACK_BYTES
        || bytes.ptr.is_null()
    {
        plan.invalid = true;
        return;
    }
    // SAFETY: the validated stack bytes are borrowed until this call returns.
    plan.stacks.push(unsafe { bytes.bytes() }.to_vec());
}

#[allow(clippy::too_many_lines)]
fn journal_discard(
    world: &pumpkin_core::world::World,
    actor: &Entity,
    archive: Option<(u64, Option<&[u8]>)>,
    plan: impl FnOnce(NbtCompound) -> Option<DiscardPlan>,
) -> Option<()> {
    use crate::menu_checkpoint::{
        self,
        transfer::entity::{self as image, DiscardEntityStorage},
    };
    use crate::saved_data::{self, TransferOutcome};

    let server = world.server.upgrade()?;
    let gate = world.try_entity_checkpoint()?;
    let mutation = actor.try_checkpoint_mutation()?;
    if actor.is_removed()
        || actor.get_vehicle().is_some()
        || !std::ptr::eq(world, actor.world.load().as_ref())
    {
        return None;
    }
    let id = actor.entity_uuid;
    let pos = actor.chunk_pos.load();
    let live = world.get_entity_by_id(actor.entity_id)?;
    if !std::ptr::eq(live.get_entity(), actor)
        || !live.saves_with_chunk()
        || live
            .chunk_lifecycle_anchor()
            .is_some_and(|anchor| anchor != pos)
        || actor
            .removal_reason
            .load()
            .is_some_and(|reason| !reason.should_save())
    {
        return None;
    }
    let root = &world.level.level_folder.root_folder;
    for candidate in server
        .worlds
        .load()
        .iter()
        .filter(|candidate| candidate.level.level_folder.root_folder == *root)
    {
        let (live, dormant) = candidate.entity_uuid_locations(id)?;
        if !dormant.is_empty()
            || if std::ptr::eq(world, candidate.as_ref()) {
                live.as_slice() != [pos]
            } else {
                !live.is_empty()
            }
        {
            return None;
        }
    }
    let mut checkpoint = menu_checkpoint::transfer::block::wait(
        &server,
        world.root_entity_checkpoint(&gate, pos, id),
    )
    .ok()?;
    if !checkpoint.is_active() {
        return None;
    }
    let mut record = pumpkin_nbt::compound::NbtCompound::new();
    live.write_nbt(&mut record);
    let prior = checkpoint.record().ok()?;
    menu_checkpoint::transfer::block::wait(
        &server,
        checkpoint.replace(prior.as_ref(), Some(&record)),
    )
    .ok()?;
    let dimension = menu_checkpoint::dimension_key(world)?;
    let before = image::encode(&dimension, id, &record)?;
    let result = plan(record)?;
    let archive = if let Some((key, expected)) = archive {
        Some(crate::block_output::archive_edit(
            &abi::OutputArchiveEdit {
                key,
                expected_present: expected.is_some(),
                expected: Str::new(expected.unwrap_or_default()),
                replacement: Str::new(result.replacement.as_deref()?),
            },
        )?)
    } else {
        None
    };
    let source = DiscardEntityStorage {
        server: &server,
        checkpoint,
        id,
        dimension,
    };
    let path = saved_data::world_save_path(world);
    let outcome = if result.stacks.is_empty() && result.terrain_drops.is_none() {
        commit_journal_discard(&path, archive?, id, before, &mut { source })
    } else {
        let plans = if let Some(terrain) = result.terrain_drops {
            terrain
        } else {
            let stacks = result
                .stacks
                .iter()
                .map(|stack| Str::new(stack))
                .collect::<Vec<_>>();
            crate::block_output::ground_drop_plans_with(
                world,
                actor.pos.load(),
                &stacks,
                crate::stacks::read_exact_stack,
            )?
        };
        let ids = plans
            .iter()
            .map(menu_checkpoint::DropPlan::id)
            .collect::<Option<Vec<_>>>()?;
        let mut storage = DeathDropStorage {
            id,
            source,
            outputs: crate::block_output::OutputAbsence {
                server: &server,
                world,
                ids: &ids,
            },
        };
        if let Some(archive) = archive {
            let transfer = discard_drop_transfer(archive, id, before, &plans)?;
            saved_data::commit_persisted_archive_transfer(&path, &transfer, &mut storage)
        } else {
            let transfer = death_drop_transfer(id, before, &plans)?;
            saved_data::commit_transfer(&path, &transfer, &mut storage)
        }
    };
    match outcome {
        TransferOutcome::Rejected(_) => return None,
        TransferOutcome::CommittedPending(_) => {
            saved_data::fail_stop("entity discard requires recovery")
        }
        TransferOutcome::Applied => {}
    }
    // The world checkpoint stays held until normal disposal has removed the
    // live source. Do not pre-mark it removed: that makes disposal skip the
    // index, tracking packets, and the native actor's removal callback.
    drop(mutation);
    actor.remove();
    Some(())
}

pub unsafe extern "C" fn discard_journaled(
    raw_world: WorldRef,
    raw: abi::EntityRef,
    key: u64,
    expected_present: bool,
    expected: Str,
    ctx: *mut c_void,
    plan: unsafe extern "C" fn(*mut c_void, Str, abi::Sink) -> bool,
) -> bool {
    // SAFETY: the caller provides borrowed handles and a synchronous planner.
    unsafe {
        discard_journaled_impl(
            raw_world,
            raw,
            key,
            expected_present,
            expected,
            ctx,
            plan,
            false,
        )
    }
}

pub unsafe extern "C" fn discard_archive_drops(
    raw_world: WorldRef,
    raw: abi::EntityRef,
    key: u64,
    expected_present: bool,
    expected: Str,
    ctx: *mut c_void,
    plan: unsafe extern "C" fn(*mut c_void, Str, abi::Sink) -> bool,
) -> bool {
    // SAFETY: the caller provides borrowed handles and a synchronous planner.
    unsafe {
        discard_journaled_impl(
            raw_world,
            raw,
            key,
            expected_present,
            expected,
            ctx,
            plan,
            true,
        )
    }
}

#[allow(clippy::too_many_arguments)]
unsafe fn discard_journaled_impl(
    raw_world: WorldRef,
    raw: abi::EntityRef,
    key: u64,
    expected_present: bool,
    expected: Str,
    ctx: *mut c_void,
    plan: unsafe extern "C" fn(*mut c_void, Str, abi::Sink) -> bool,
    drops: bool,
) -> bool {
    if !crate::content::in_world_tick(raw_world)
        || expected.len > abi::MAX_SAVED_DATA_BYTES
        || (!expected_present && expected.len != 0)
        || (expected.len != 0 && expected.ptr.is_null())
    {
        return false;
    }
    // SAFETY: the world, entity and expected archive bytes are borrowed for this call.
    let (Some(world), Some(base)) = (unsafe { world(raw_world) }, unsafe { entity(raw) }) else {
        return false;
    };
    if base.get_player().is_some() {
        return false;
    }
    // SAFETY: the expected descriptor was checked above.
    let expected = expected_present.then(|| unsafe { expected.bytes() });
    journal_discard(world, base.get_entity(), Some((key, expected)), |record| {
        let bytes = Nbt::from(record).write_canonical();
        if bytes.len() > abi::MAX_BLOCK_ENTITY_BYTES {
            return None;
        }
        let mut result = DiscardPlan::default();
        let sink = abi::Sink {
            ctx: (&raw mut result).cast(),
            put: if drops {
                collect_discard_drop_plan
            } else {
                collect_discard_plan
            },
        };
        // SAFETY: the pure planner and sink borrow only the checkpointed image.
        let accepted = unsafe { plan(ctx, Str::new(&bytes), sink) };
        (accepted && !result.invalid).then_some(result)
    })
    .is_some()
}

pub unsafe extern "C" fn discard_actor_drop(
    raw_world: WorldRef,
    raw: abi::EntityRef,
    expected: Str,
    stack: Str,
) -> bool {
    if !crate::content::in_world_tick(raw_world)
        || expected.len > abi::MAX_ENTITY_DATA_BYTES
        || (expected.len != 0 && expected.ptr.is_null())
        || stack.len == 0
        || stack.len > abi::MAX_STACK_BYTES
        || stack.ptr.is_null()
    {
        return false;
    }
    // SAFETY: the caller borrows the world, actor and bounded byte slices.
    let (Some(world), Some(actor)) = (unsafe { world(raw_world) }, unsafe { entity(raw) }) else {
        return false;
    };
    if actor.get_player().is_some() {
        return false;
    }
    // SAFETY: the descriptors were checked and are borrowed for this call.
    let (expected, stack) = unsafe { (expected.bytes(), stack.bytes()) };
    journal_actor_item_drops(world, actor.get_entity(), expected, vec![stack.to_vec()])
}

/// Settle an exact unmounted native source into ordinary items at its live origin.
pub fn journal_actor_item_drops(
    world: &pumpkin_core::world::World,
    actor: &Entity,
    expected: &[u8],
    stacks: Vec<Vec<u8>>,
) -> bool {
    journal_discard(world, actor, None, |record| {
        (record.get_list("Passengers").is_none_or(<[_]>::is_empty)
            && crate::native_entity::checkpoint_matches(&record, expected))
        .then_some(DiscardPlan {
            stacks,
            ..DiscardPlan::default()
        })
    })
    .is_some()
}

/// The source and its positional payout use the same native retirement
/// transaction; no second tree-specific persistence or direct item spawn.
pub fn journal_terrain_loot(
    world: &pumpkin_core::world::World,
    actor: &Entity,
    expected: &[u8],
    cells: &[(
        pumpkin_util::math::position::BlockPos,
        pumpkin_data::BlockStateId,
    )],
) -> bool {
    use pumpkin_core::world::loot::{LootContextParameters, generate_loot_from_handle};
    use pumpkin_data::{Block, BlockState, item_stack::ItemStack};

    journal_discard(world, actor, None, |record| {
        if !crate::native_entity::is_terrain_capture(&record)
            || !crate::native_entity::checkpoint_matches(&record, expected)
            || record
                .get_list("Passengers")
                .is_some_and(|passengers| !passengers.is_empty())
        {
            return None;
        }
        let mut drops = Vec::new();
        if world.level_info.load().game_rules.block_drops {
            for &(position, state) in cells {
                let params = LootContextParameters {
                    world: Some(world),
                    block_state: Some(BlockState::from_id(state)),
                    position: Some(position.to_centered_f64()),
                    tool: Some(ItemStack::EMPTY.clone()),
                    ..Default::default()
                };
                let block = Block::from_state_id(state);
                let loot = block
                    .loot_table
                    .and_then(|key| world.get_loot_table(key))
                    .map_or_else(
                        || {
                            pumpkin_data::content::item(block.item_id)
                                .filter(|entry| {
                                    entry.block.is_some_and(|owner| owner.id == block.id)
                                })
                                .map_or_else(Vec::new, |entry| vec![ItemStack::new(1, entry.item)])
                        },
                        |table| {
                            generate_loot_from_handle(
                                &table,
                                pumpkin_util::random::get_seed() as i64,
                                &params,
                            )
                        },
                    );
                for stack in loot {
                    if drops.len() == abi::MAX_NATIVE_TERRAIN_LANDING_DROPS {
                        return None;
                    }
                    let center = position.to_centered_f64();
                    drops.push(crate::stacks::ordinary_item_publication(
                        world,
                        abi::Vec3([center.x, center.y, center.z]),
                        stack,
                    )?);
                }
            }
        }
        Some(DiscardPlan {
            terrain_drops: Some(drops),
            ..DiscardPlan::default()
        })
    })
    .is_some()
}
