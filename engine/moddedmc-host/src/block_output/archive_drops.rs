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
use pumpkin_core::world::{BlockCellSnapshot, World};
use pumpkin_data::BlockStateId;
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

pub static TABLE: abi::ArchiveDropsV1 = abi::ArchiveDropsV1 {
    size: size_of::<abi::ArchiveDropsV1>(),
    spawn,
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
