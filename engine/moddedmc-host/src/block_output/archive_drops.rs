//! One archive claim and a batch of deferred native item publications.
use super::{OutputAbsence, archive_edit, optional_entity};
use crate::{
    content,
    menu_checkpoint::{
        DropPlan, dimension_key,
        transfer::{
            Edit, Target, Transfer,
            block::wait,
            entity::{self as image, LiveEntityStorage},
        },
    },
    player_transactions::publication,
    saved_data::{self, TransferOutcome},
};
use moddedmc_api::abi::{self, Str, WorldRef};
use pumpkin_core::entity::{
    EntityBase, decoration::item_frame::ItemFrameEntity, vehicle::minecart::AbstractMinecart,
};
use pumpkin_core::plugin::{
    api::events::entity::{entity_spawn::EntitySpawnEvent, item_spawn::ItemSpawnEvent},
    block::block_drop_item::BlockDropItemEvent,
};
use pumpkin_core::world::{BlockCellSnapshot, World, loot::LootContextParameters};
use pumpkin_data::{BlockStateId, fluid::Fluid};
use pumpkin_data::{data_component_impl::CustomNameImpl, item::Item, item_stack::ItemStack};
use pumpkin_nbt::Nbt;
use pumpkin_util::math::{position::BlockPos, vector3::Vector3};
use std::sync::atomic::Ordering;
use uuid::Uuid;

#[cfg(test)]
mod tests;

// Record the last admission step in the calling test thread only. The public ABI stays boolean.
macro_rules! phase {
    ($name:literal) => {
        #[cfg(test)]
        tests::phase($name);
    };
}

pub static TABLE: abi::ArchiveDropsV1Evaporation = abi::ArchiveDropsV1Evaporation {
    base: abi::ArchiveDropsV1 {
        size: size_of::<abi::ArchiveDropsV1Evaporation>(),
        spawn,
    },
    admit_evaporation,
    settle_evaporation,
};

pub static TABLE_V2: abi::ArchiveDropsV2Actor = abi::ArchiveDropsV2Actor {
    base: abi::ArchiveDropsV2 {
        base: abi::ArchiveDropsV1 {
            size: size_of::<abi::ArchiveDropsV2Actor>(),
            spawn,
        },
        discard: crate::entities::discard_archive_drops,
    },
    discard_actor: crate::entities::discard_actor_drop,
};

pub static TABLE_V3: abi::ArchiveDropsV3 = abi::ArchiveDropsV3 {
    base: abi::ArchiveDropsV2 {
        base: abi::ArchiveDropsV1 {
            size: size_of::<abi::ArchiveDropsV3>(),
            spawn,
        },
        discard: crate::entities::discard_archive_drops,
    },
    spawn_with_held,
};

unsafe extern "C" fn spawn_with_held(
    raw: WorldRef,
    origin: abi::Vec3,
    stacks: *const Str,
    count: usize,
    archive: *const abi::OutputArchiveEdit,
    guard: *const abi::OutputCellGuard,
    held: *const abi::OutputHeldEdit,
) -> bool {
    if !(1..=abi::MAX_BLOCK_BREAK_DROPS).contains(&count)
        || stacks.is_null()
        || saved_data::external_checkpoint().is_some()
    {
        return false;
    }
    // SAFETY: every descriptor is borrowed until return.
    let (Some(world), Some(archive), Some(guard), Some(held)) = (
        unsafe { content::world(raw) },
        unsafe { archive.as_ref() },
        unsafe { guard.as_ref() },
        unsafe { held.as_ref() },
    ) else {
        return false;
    };
    if guard.incarnation == 0 {
        return false;
    }
    let [x, y, z] = origin.0;
    let origin = Vector3::new(x, y, z);
    if ![x, y, z].into_iter().all(f64::is_finite) {
        return false;
    }
    let pos = BlockPos::floored_v(origin);
    if !world.is_in_build_limit(pos) || !world.level.is_chunk_loaded(&pos.chunk_position()) {
        return false;
    }
    // SAFETY: count was bounded and the stack array is borrowed for this call.
    let stacks = unsafe { std::slice::from_raw_parts(stacks, count) };
    let Some(publications) =
        super::ground_drop_plans_with(world, origin, stacks, crate::stacks::read_exact_stack)
            .and_then(|plans| plans.iter().map(publication).collect())
    else {
        return false;
    };
    let cell = abi::ArchiveCellEdit {
        position: guard.position,
        state: guard.state,
        incarnation: guard.incarnation,
        expected: guard.expected,
        replacement_state: guard.state,
        replacement: guard.expected,
    };
    crate::player_transactions::compare_held_archive_outputs(
        raw,
        archive,
        held,
        &cell,
        publications,
    )
}

pub fn transfer(archive: Edit, plans: &[DropPlan]) -> Option<Transfer> {
    if !matches!(archive.target, Target::Archive(_)) || plans.len() > abi::MAX_BLOCK_BREAK_DROPS {
        return None;
    }
    let mut edits = Vec::with_capacity(plans.len() + 1);
    edits.push(archive);
    for plan in plans {
        edits.push(publication(plan)?);
    }
    Some(Transfer {
        id: Uuid::new_v4(),
        edits,
    })
}

fn source(raw: &abi::OutputCellGuard) -> Option<(BlockPos, BlockCellSnapshot)> {
    if raw.incarnation == 0 {
        return None;
    }
    Some((
        content::block_pos(raw.position),
        BlockCellSnapshot {
            state: BlockStateId::from_runtime_id(raw.state)?,
            incarnation: raw.incarnation,
            entity: Some(optional_entity(raw.expected)??),
        },
    ))
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum CartSettlement {
    Keep,
    Remove,
    Replace,
    Destroy,
}

#[derive(Clone, Copy)]
enum NativeSource<'a> {
    Frame(&'a ItemFrameEntity, &'a str, &'a [u8]),
    Cart(&'a AbstractMinecart, &'a str, &'a [u8], CartSettlement),
}

impl NativeSource<'_> {
    fn entity(&self) -> &dyn EntityBase {
        match self {
            Self::Frame(frame, ..) => *frame,
            Self::Cart(cart, ..) => *cart,
        }
    }
}

#[allow(clippy::too_many_lines)]
fn commit(
    world: &World,
    origin: Vector3<f64>,
    stacks: &[Str],
    archive: Edit,
    guard: Option<(BlockPos, BlockCellSnapshot)>,
    native: Option<&NativeSource<'_>>,
) -> Option<()> {
    if saved_data::external_checkpoint().is_some()
        || [origin.x, origin.y, origin.z]
            .iter()
            .any(|v| !v.is_finite())
    {
        return None;
    }
    let server = world.server.upgrade()?;
    phase!("entity checkpoint");
    let gate = world.try_entity_checkpoint()?;
    let mutation = if let Some(native) = native {
        Some(native.entity().get_entity().try_checkpoint_mutation()?)
    } else {
        None
    };
    let mut edit = None;
    let origin = if let Some(native) = native {
        let base = native.entity().get_entity();
        let matches = match native {
            NativeSource::Frame(frame, owner, expected) => {
                crate::private_container::matches_frame_source(frame, owner, expected)
            }
            NativeSource::Cart(cart, owner, expected, _) => {
                crate::private_container::matches_cart_source(cart, owner, expected)
            }
        };
        if base.is_removed()
            || base.get_vehicle().is_some()
            || !std::ptr::eq(world, base.world.load().as_ref())
            || !matches
        {
            return None;
        }
        let id = base.entity_uuid;
        let pos = base.chunk_pos.load();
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
        wait(&server, world.flush_entity_checkpoint(&gate, pos)).ok()?;
        let record = world.checkpointed_entity_record(&gate, pos, id)?;
        match native {
            NativeSource::Frame(frame, ..) => {
                frame.private_source_matches_record(&record).then_some(())?;
            }
            NativeSource::Cart(cart, _, _, mode) => {
                cart.private_source_matches_record(&record).then_some(())?;
                if *mode != CartSettlement::Keep {
                    if record
                        .get_list("Passengers")
                        .is_some_and(|passengers| !passengers.is_empty())
                    {
                        return None;
                    }
                    let dimension = dimension_key(world)?;
                    let before = image::encode(&dimension, id, &record)?;
                    let after = if *mode == CartSettlement::Replace {
                        Some(image::encode(
                            &dimension,
                            id,
                            &cart.empty_replacement_record(&record)?,
                        )?)
                    } else {
                        None
                    };
                    edit = Some((
                        Edit {
                            target: Target::Entity(id),
                            before: Some(before),
                            after,
                        },
                        LiveEntityStorage {
                            server: &server,
                            world,
                            gate: &gate,
                            pos,
                            id,
                            dimension,
                        },
                    ));
                }
            }
        }
        base.pos.load()
    } else {
        origin
    };
    phase!("loaded origin");
    let position = BlockPos::floored_v(origin);
    if !world.is_in_build_limit(position)
        || !world.level.is_chunk_loaded(&position.chunk_position())
    {
        return None;
    }
    let cart_drop = if let Some(NativeSource::Cart(cart, _, _, CartSettlement::Destroy)) = native
        && world.level_info.load().game_rules.entity_drops
    {
        let mut stack = ItemStack::new(1, &Item::CHEST_MINECART);
        if let Some(name) = cart.get_entity().custom_name.load().as_ref() {
            stack.set_data_component(CustomNameImpl { name: name.clone() });
        }
        Some(Nbt::from(stack.to_nbt()?).write_canonical())
    } else {
        None
    };
    let mut stacks = stacks.to_vec();
    if let Some(drop) = &cart_drop {
        stacks.push(Str::new(drop));
    }
    phase!("drop plan");
    let plans =
        super::ground_drop_plans_with(world, origin, &stacks, crate::stacks::read_exact_stack)?;
    let ids = plans.iter().map(DropPlan::id).collect::<Option<Vec<_>>>()?;
    phase!("archive and publication plan");
    let mut transfer = transfer(archive, &plans)?;
    if let Some((edit, source)) = edit {
        transfer.edits.push(edit);
        let mut storage = crate::entities::DeathDropStorage {
            id: source.id,
            source,
            outputs: OutputAbsence {
                server: &server,
                world,
                ids: &ids,
            },
        };
        match saved_data::commit_persisted_archive_transfer(
            &saved_data::world_save_path(world),
            &transfer,
            &mut storage,
        ) {
            TransferOutcome::Rejected(_) => return None,
            TransferOutcome::CommittedPending(_) => {
                saved_data::fail_stop("private cart settlement requires recovery")
            }
            TransferOutcome::Applied => {}
        }
        if let Some(&NativeSource::Cart(cart, _, _, mode)) = native {
            if mode == CartSettlement::Replace {
                cart.publish_empty_replacement();
            } else {
                cart.get_entity().removed.store(true, Ordering::Release);
                drop(mutation);
                cart.get_entity().remove();
            }
        }
        return Some(());
    }
    let decide = || {
        phase!("durable archive decision");
        let mut storage = OutputAbsence {
            server: &server,
            world,
            ids: &ids,
        };
        match saved_data::commit_persisted_archive_transfer(
            &saved_data::world_save_path(world),
            &transfer,
            &mut storage,
        ) {
            TransferOutcome::Rejected(reason) => {
                #[cfg(test)]
                tests::rejected(&reason);
                #[cfg(not(test))]
                let _ = reason;
                None
            }
            TransferOutcome::Applied => Some(()),
            TransferOutcome::CommittedPending(_) => {
                saved_data::fail_stop("archive drop batch requires recovery")
            }
        }
    };
    if let Some((position, expected)) = guard {
        phase!("block checkpoint");
        world.with_block_checkpoint(&gate, position, |checkpoint| {
            phase!("live source snapshot");
            if checkpoint.snapshot().as_ref() != Some(&expected) {
                return None;
            }
            // The claim depends on this source's identity even though it is read-only.
            phase!("durable source flush");
            wait(&server, checkpoint.flush()).ok()?;
            decide()
        })?;
        return Some(());
    }
    decide()
}

unsafe extern "C" fn spawn(
    raw: WorldRef,
    origin: abi::Vec3,
    stacks: *const Str,
    count: usize,
    archive: *const abi::OutputArchiveEdit,
    guard: *const abi::OutputCellGuard,
) -> bool {
    if count > abi::MAX_BLOCK_BREAK_DROPS || (count != 0 && stacks.is_null()) {
        return false;
    }
    // SAFETY: the world and optional descriptors are borrowed until return.
    let (Some(world), Some(archive), guard) = (
        unsafe { content::world(raw) },
        unsafe { archive.as_ref() }.and_then(archive_edit),
        unsafe { guard.as_ref() },
    ) else {
        return false;
    };
    let guard = if let Some(guard) = guard {
        let Some(guard) = source(guard) else {
            return false;
        };
        Some(guard)
    } else {
        None
    };
    let stacks = if count == 0 {
        &[]
    } else {
        // SAFETY: the caller borrows count initialized stack descriptors for this call.
        unsafe { std::slice::from_raw_parts(stacks, count) }
    };
    let [x, y, z] = origin.0;
    commit(world, Vector3::new(x, y, z), stacks, archive, guard, None).is_some()
}

struct Evaporation {
    carrier: BlockPos,
    target: BlockPos,
    before: BlockStateId,
    proposed: BlockStateId,
}

fn evaporation_states(before: BlockStateId, proposed: BlockStateId) -> bool {
    let old = before.to_state();
    let after = proposed.to_state();
    before != proposed
        && before.is_vanilla()
        && proposed.is_vanilla()
        && old.hardness >= 0.0
        && !old.has_block_entity()
        && !old.is_liquid()
        && !old.is_waterlogged()
        && after.is_liquid()
        && !after.is_waterlogged()
        && !after.has_block_entity()
        && Item::from_id(proposed.to_block().item_id).is_some_and(|item| item != &Item::AIR)
        && Fluid::of_block_state(proposed).matches_type(&Fluid::WATER)
}

/// Side-effect-free admission used both before machine payment and at the
/// arrival of that exact paid plan. No native loot is rolled here.
fn evaporation_site(
    world: &World,
    raw: WorldRef,
    site: &abi::EvaporatedBlockSite,
) -> Option<Evaporation> {
    if !content::strict_serial_content_tick(raw) || !world.dimension.water_evaporates {
        return None;
    }
    let carrier = content::block_pos(site.carrier);
    let target = content::block_pos(site.target);
    let before = BlockStateId::from_runtime_id(site.expected)?;
    let proposed = BlockStateId::from_runtime_id(site.proposed)?;
    let carrier_state = world.get_block_state_id_if_loaded(&carrier)?;
    if carrier == target
        || !content::owns_block_in_tick(raw, carrier_state)
        || world.content_entity_snapshot(&carrier).is_none()
        || !world.is_in_build_limit(target)
        || world.get_block_state_id_if_loaded(&target) != Some(before)
        || !evaporation_states(before, proposed)
        || pumpkin_core::world::is_protected_cell(before)
        || world.get_block_entity(&target).is_some()
        || crate::read_block_id(world, &target).is_some()
        || world
            .custom_block_entity_data
            .get(&target)
            .is_some_and(|data| !data.is_empty())
    {
        return None;
    }
    let server = world.server.upgrade()?;
    // A speculative roll must never call an external cancellable handler
    // and then attempt the already-scheduled paid output a second time.
    if server.plugin_manager.has_handlers::<BlockDropItemEvent>()
        || server.plugin_manager.has_handlers::<EntitySpawnEvent>()
        || server.plugin_manager.has_handlers::<ItemSpawnEvent>()
    {
        return None;
    }
    Some(Evaporation {
        carrier,
        target,
        before,
        proposed,
    })
}

unsafe extern "C" fn admit_evaporation(
    raw: WorldRef,
    site: *const abi::EvaporatedBlockSite,
) -> bool {
    // SAFETY: both the world and initialized site are borrowed for this call.
    let (Some(world), Some(site)) = (unsafe { content::world(raw) }, unsafe { site.as_ref() }) else {
        return false;
    };
    evaporation_site(world, raw, site).is_some()
}

unsafe extern "C" fn settle_evaporation(
    raw: WorldRef,
    site: *const abi::EvaporatedBlockSite,
    archive: *const abi::OutputArchiveEdit,
    guard: *const abi::OutputCellGuard,
) -> bool {
    // SAFETY: all handles and exact input descriptors are borrowed synchronously.
    let (Some(world), Some(site), Some(archive), Some(guard)) = (unsafe {
        (
            content::world(raw),
            site.as_ref(),
            archive.as_ref(),
            guard.as_ref(),
        )
    }) else {
        return false;
    };
    settle_evaporation_inner(world, raw, site, archive, guard).is_some()
}

fn settle_evaporation_inner(
    world: &World,
    raw: WorldRef,
    site: &abi::EvaporatedBlockSite,
    archive: &abi::OutputArchiveEdit,
    guard: &abi::OutputCellGuard,
) -> Option<()> {
    if saved_data::external_checkpoint().is_some() {
        return None;
    }
    let admitted = evaporation_site(world, raw, site)?;
    let (carrier, expected) = source(guard)?;
    if carrier != admitted.carrier {
        return None;
    }
    let (state, identity, nbt) = world.content_entity_snapshot(&carrier)?;
    if state != expected.state
        || identity != expected.incarnation
        || Some(&nbt) != expected.entity.as_ref()
    {
        return None;
    }
    let source_cell = crate::menu_checkpoint::transfer::block::ContentEntitySettlement {
        position: carrier,
        expected: expected.clone(),
        replacement: expected.entity.clone()?,
    };
    let archive = super::owned_guarded_archive(raw, &[source_cell], archive)?;
    let proposed = admitted.proposed;
    // This is a proposed state's ordinary no-tool loot, with no live
    // destination entity or player attributed to it. Existing native
    // transforms run without borrowing the machine's content-tick authority.
    let block_drops = world.level_info.load().game_rules.block_drops;
    let loot = if block_drops {
        let shared = content::shared(world)?;
        let params = LootContextParameters {
            world: Some(shared.as_ref()),
            block_state: Some(proposed.to_state()),
            position: Some(admitted.target.to_centered_f64()),
            killed_by_player: Some(false),
            ..Default::default()
        };
        content::without_tick_owner(|| {
            pumpkin_core::block::collect_loot(&shared, proposed.to_block(), &admitted.target, &params)
        })
    } else {
        Vec::new()
    };
    if world.level_info.load().game_rules.block_drops != block_drops {
        return None;
    }
    let plans = super::native_block_drops(world, &admitted.target, loot)?;
    settle_evaporation_plans(world, admitted, expected, archive, &plans)
}

fn settle_evaporation_plans(
    world: &World,
    admitted: Evaporation,
    expected: BlockCellSnapshot,
    archive: Edit,
    plans: &[DropPlan],
) -> Option<()> {
    let target = BlockCellSnapshot {
        state: admitted.before,
        incarnation: 0,
        entity: None,
    };
    let ids = plans.iter().map(DropPlan::id).collect::<Option<Vec<_>>>()?;
    let transfer = transfer(archive, plans)?;
    let server = world.server.upgrade()?;
    let gate = world.try_entity_checkpoint()?;
    let positions = [admitted.carrier, admitted.target];
    let (result, changes) = world.with_block_checkpoints(&gate, &positions, |checkpoints| {
        let [carrier, destination] = checkpoints else {
            return None;
        };
        if carrier.snapshot().as_ref() != Some(&expected)
            || destination.snapshot().as_ref() != Some(&target)
        {
            return None;
        }
        // Both read-only preimages are pinned. One durable chunk flush covers
        // both when they share a chunk; no terrain mutation is journaled.
        wait(&server, carrier.flush()).ok()?;
        if admitted.carrier.chunk_position() != admitted.target.chunk_position() {
            wait(&server, destination.flush()).ok()?;
        }
        let mut storage = OutputAbsence {
            server: &server,
            world,
            ids: &ids,
        };
        match saved_data::commit_persisted_archive_transfer(
            &saved_data::world_save_path(world),
            &transfer,
            &mut storage,
        ) {
            TransferOutcome::Rejected(_) => None,
            TransferOutcome::Applied => Some(()),
            TransferOutcome::CommittedPending(_) => {
                saved_data::fail_stop("evaporated block archive requires recovery")
            }
        }
    })?;
    if !changes.is_empty() {
        saved_data::fail_stop("evaporated block changed a guarded cell");
    }
    result
}

pub fn commit_frame(
    frame: &ItemFrameEntity,
    owner: &str,
    expected: &[u8],
    stacks: &[Str],
    archive: Edit,
) -> bool {
    let world = frame.get_entity().world.load_full();
    commit(
        &world,
        frame.get_entity().pos.load(),
        stacks,
        archive,
        None,
        Some(&NativeSource::Frame(frame, owner, expected)),
    )
    .is_some()
}

pub fn commit_cart(
    cart: &AbstractMinecart,
    owner: &str,
    expected: &[u8],
    mode: CartSettlement,
    stacks: &[Str],
    archive: Edit,
) -> bool {
    let world = cart.get_entity().world.load_full();
    commit(
        &world,
        cart.get_entity().pos.load(),
        stacks,
        archive,
        None,
        Some(&NativeSource::Cart(cart, owner, expected, mode)),
    )
    .is_some()
}

#[cfg(test)]
mod evaporation_tests {
    use super::*;
    use pumpkin_data::Block;

    #[test]
    fn evaporation_admits_only_paid_intrinsic_water_states_at_dry_native_cells() {
        let air = Block::AIR.default_state.id;
        let gold = Block::GOLD_BLOCK.default_state.id;
        let kelp = Block::KELP.default_state.id;
        let seagrass = Block::SEAGRASS.default_state.id;
        assert!(evaporation_states(gold, kelp));
        assert!(evaporation_states(air, seagrass));
        assert!(!evaporation_states(air, Block::KELP_PLANT.default_state.id));
        assert!(!evaporation_states(air, Block::TALL_SEAGRASS.default_state.id));
        assert!(!evaporation_states(air, Block::WATER.default_state.id));
        assert!(!evaporation_states(air, Block::SEA_PICKLE.default_state.id));
        assert!(!evaporation_states(air, Block::OAK_STAIRS.default_state.id));
        assert!(!evaporation_states(Block::WATER.default_state.id, kelp));
        assert!(!evaporation_states(Block::CHEST.default_state.id, kelp));
        assert!(!evaporation_states(Block::BEDROCK.default_state.id, kelp));
        assert!(!evaporation_states(kelp, kelp));
    }
}
