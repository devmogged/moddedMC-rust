//! Sided block automation falls back to adjacent native vehicle inventories.
use std::sync::Arc;

use moddedmc_api::abi::{self, Pos, Sink, Str, WorldRef};
use pumpkin_core::{
    entity::EntityBase,
    world::{BlockCellCheckpoint, World},
};
use pumpkin_data::{BlockDirection, entity::EntityType, item_stack::ItemStack};
use pumpkin_nbt::{compound::NbtCompound, tag::NbtTag};
use pumpkin_util::{math::boundingbox::BoundingBox, random::get_seed};

use super::{
    EntityContentStorage, NativeDelta, commit_native_edits, items, records, transfer_stacks,
};
use crate::{
    block_output::{owned_guarded_archive, owned_guarded_archive_witness},
    containers::{Handler, content_handler, handler, put_at},
    content::{block_pos, in_world_tick, world},
    menu_checkpoint::transfer::{
        Edit,
        block::{
            ContentEntitySettlement, MixedDestination, decode_participant, with_mixed_destination,
        },
    },
    stacks::read_exact_stack,
};

pub static TRANSFER: abi::MixedItemTransferV4 = table(size_of::<abi::MixedItemTransferV4>());

pub static ARCHIVE_TRANSFER: abi::MixedItemTransferV5 =
    archive_table(size_of::<abi::MixedItemTransferV5>());

pub static ARCHIVE_DEBIT: abi::MixedItemTransferV6 = abi::MixedItemTransferV6 {
    base: archive_table(size_of::<abi::MixedItemTransferV6>()),
    compare_adjacent_archive_debit,
};

const fn archive_table(size: usize) -> abi::MixedItemTransferV5 {
    abi::MixedItemTransferV5 {
        base: table(size),
        compare_adjacent_archive,
    }
}

const fn table(size: usize) -> abi::MixedItemTransferV4 {
    abi::MixedItemTransferV4 {
        base: abi::MixedItemTransferV3 {
            size,
            compare: super::compare::<3, false>,
        },
        adjacent,
        adjacent_accepts,
        compare_adjacent,
    }
}

// NeoForge 26.3 registers a distinct ENTITY_AUTOMATION capability. Its
// inventory/equipment access for other entities (including players) is not it.
const VEHICLES: [EntityType; 13] = [
    EntityType::CHEST_MINECART,
    EntityType::HOPPER_MINECART,
    EntityType::ACACIA_CHEST_BOAT,
    EntityType::BIRCH_CHEST_BOAT,
    EntityType::CHERRY_CHEST_BOAT,
    EntityType::DARK_OAK_CHEST_BOAT,
    EntityType::JUNGLE_CHEST_BOAT,
    EntityType::MANGROVE_CHEST_BOAT,
    EntityType::OAK_CHEST_BOAT,
    EntityType::SPRUCE_CHEST_BOAT,
    EntityType::BAMBOO_CHEST_RAFT,
    EntityType::PALE_OAK_CHEST_BOAT,
    EntityType::POPLAR_CHEST_BOAT,
];

fn vehicle(world: &World, bounds: &BoundingBox, base: &dyn EntityBase) -> Option<Handler> {
    let actor = base.get_entity();
    if actor.is_removed()
        || actor.has_vehicle()
        || actor.has_passengers()
        || !std::ptr::eq(world, actor.world.load().as_ref())
        || !actor.bounding_box.load().intersects(bounds)
        || !VEHICLES.iter().any(|kind| kind.id == actor.entity_type.id)
        || crate::mobs::registered_kind(base).is_some()
        || !base.has_container_inventory()
    {
        return None;
    }
    // Don't claim a private cart or unpack deferred loot to inspect its cargo.
    Some(Handler {
        container: base.checkpoint_container_inventory()?,
        side: None,
    })
}

fn vehicle_at(
    world: &World,
    position: Pos,
    selected: &abi::AdjacentItemInventory,
) -> Option<(Arc<dyn EntityBase>, Handler)> {
    let position = block_pos(position);
    if world.get_block_state_id_if_loaded(&position)?.as_u32() != selected.state {
        return None;
    }
    let entity = world.get_entity_by_uuid(uuid::Uuid::from_bytes(selected.entity))?;
    let port = vehicle(world, &BoundingBox::from_block(&position), entity.as_ref())?;
    (port.slots() == selected.slots as usize).then_some((entity, port))
}

unsafe extern "C" fn adjacent(
    raw: WorldRef,
    position: Pos,
    face: u8,
    selected: *mut abi::AdjacentItemInventory,
    sink: Sink,
) -> bool {
    // SAFETY: the live world and result descriptor are lent for this call.
    let (Some(world), Some(selected)) = (unsafe { world(raw) }, unsafe { selected.as_mut() })
    else {
        return false;
    };
    if !in_world_tick(raw)
        || BlockDirection::all().get(usize::from(face)).is_none()
        || handler(raw, position, face).is_some()
        || content_handler(raw, position, face).is_some()
    {
        return false;
    }
    let position = block_pos(position);
    let Some(state) = world.get_block_state_id_if_loaded(&position) else {
        return false;
    };
    let bounds = BoundingBox::from_block(&position);
    let mut eligible: Vec<_> = world
        .get_entities_at_box(&bounds)
        .into_iter()
        .filter_map(|base| {
            Some((
                base.get_entity().entity_uuid,
                vehicle(world, &bounds, base.as_ref())?,
            ))
        })
        .collect();
    // The released handler shuffles adjacent candidates before using the first provider.
    let index = if eligible.len() > 1 {
        (get_seed() % eligible.len() as u64) as usize
    } else {
        0
    };
    if eligible.is_empty() {
        return false;
    }
    let (id, port) = eligible.swap_remove(index);
    let Ok(slots) = u32::try_from(port.slots()) else {
        return false;
    };
    *selected = abi::AdjacentItemInventory {
        entity: *id.as_bytes(),
        state: state.as_u32(),
        slots,
    };
    for slot in 0..slots {
        put_at(&port.container.get_stack(slot as usize), slot, &sink);
    }
    true
}

unsafe extern "C" fn adjacent_accepts(
    raw: WorldRef,
    position: Pos,
    selected: *const abi::AdjacentItemInventory,
    slot: u32,
    offered: Str,
) -> u32 {
    // SAFETY: the world, selection and offer are borrowed for this call.
    let (Some(world), Some(selected), Some(stack)) = (
        unsafe { world(raw) },
        unsafe { selected.as_ref() },
        read_exact_stack(offered),
    ) else {
        return 0;
    };
    if !in_world_tick(raw) || stack.is_empty() {
        return 0;
    }
    let Some((_, port)) = vehicle_at(world, position, selected) else {
        return 0;
    };
    let Some(slot) = port.slot(slot) else {
        return 0;
    };
    u32::from(port.fits(slot, &port.container.get_stack(slot), &stack))
}

#[allow(clippy::too_many_arguments)]
unsafe extern "C" fn compare_adjacent(
    raw: WorldRef,
    position: Pos,
    face: u8,
    selected: *const abi::AdjacentItemInventory,
    slot: u32,
    expected: Str,
    moved: Str,
    insert: bool,
    participants: *const abi::ContentEntityEdit,
    count: usize,
) -> bool {
    // SAFETY: pass through the borrowed inputs, with no archive participant.
    unsafe {
        compare_adjacent_inner(
            raw,
            position,
            face,
            selected,
            slot,
            expected,
            moved,
            insert,
            participants,
            count,
            AdjacentArchive::None,
        )
    }
}

#[allow(clippy::too_many_arguments)]
unsafe extern "C" fn compare_adjacent_archive(
    raw: WorldRef,
    position: Pos,
    face: u8,
    selected: *const abi::AdjacentItemInventory,
    slot: u32,
    expected: Str,
    moved: Str,
    insert: bool,
    participants: *const abi::ContentEntityEdit,
    count: usize,
    archive: *const abi::OutputArchiveEdit,
) -> bool {
    // SAFETY: the caller lends this descriptor for the synchronous settlement.
    let Some(archive) = (unsafe { archive.as_ref() }) else {
        return false;
    };
    // SAFETY: pass through the same borrowed participants, vehicle and archive.
    unsafe {
        compare_adjacent_inner(
            raw,
            position,
            face,
            selected,
            slot,
            expected,
            moved,
            insert,
            participants,
            count,
            AdjacentArchive::Edit(archive),
        )
    }
}

#[derive(Clone, Copy)]
enum AdjacentArchive<'a> {
    None,
    Edit(&'a abi::OutputArchiveEdit),
    Witness(&'a abi::GuardedArchiveWitness),
}

impl<'a> AdjacentArchive<'a> {
    fn prepare(
        self,
        world: WorldRef,
        cells: &[ContentEntitySettlement],
    ) -> Option<(Option<Edit>, Option<crate::saved_data::ArchiveWitness<'a>>)> {
        match self {
            Self::None => Some((None, None)),
            Self::Edit(archive) => {
                Some((Some(owned_guarded_archive(world, cells, archive)?), None))
            }
            Self::Witness(archive) => Some((
                None,
                Some(owned_guarded_archive_witness(world, cells, archive)?),
            )),
        }
    }
}

#[allow(clippy::too_many_arguments)]
unsafe extern "C" fn compare_adjacent_archive_debit(
    raw: WorldRef,
    position: Pos,
    face: u8,
    selected: *const abi::AdjacentItemInventory,
    slot: u32,
    expected: Str,
    moved: Str,
    participants: *const abi::ContentEntityEdit,
    count: usize,
    archive: *const abi::GuardedArchiveWitness,
) -> bool {
    // SAFETY: the caller lends the witness and stack descriptors through the call.
    let Some(witness) = (unsafe { archive.as_ref() }) else {
        return false;
    };
    // SAFETY: preserve the observed vehicle and exact borrowed slot/cell preimages.
    unsafe {
        compare_adjacent_inner(
            raw,
            position,
            face,
            selected,
            slot,
            expected,
            moved,
            false,
            participants,
            count,
            AdjacentArchive::Witness(witness),
        )
    }
}

#[allow(clippy::too_many_arguments)]
unsafe fn compare_adjacent_inner(
    raw: WorldRef,
    position: Pos,
    face: u8,
    selected: *const abi::AdjacentItemInventory,
    slot: u32,
    expected: Str,
    moved: Str,
    insert: bool,
    participants: *const abi::ContentEntityEdit,
    count: usize,
    archive: AdjacentArchive<'_>,
) -> bool {
    // SAFETY: the world, selection and stack bytes are borrowed for this call.
    let (Some(world), Some(selection), Some((expected, moved)), Some(face_offset)) = (
        unsafe { world(raw) },
        unsafe { selected.as_ref() },
        transfer_stacks(expected, moved),
        BlockDirection::all()
            .get(usize::from(face))
            .map(BlockDirection::to_offset),
    ) else {
        return false;
    };
    if !in_world_tick(raw)
        || participants.is_null()
        || !(1..=abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS).contains(&count)
        || handler(raw, position, face).is_some()
        || content_handler(raw, position, face).is_some()
    {
        return false;
    }
    // SAFETY: the caller lends this bounded contiguous descriptor array until return.
    let Some(cells) = (unsafe { std::slice::from_raw_parts(participants, count) })
        .iter()
        .map(decode_participant)
        .collect::<Option<Vec<_>>>()
    else {
        return false;
    };
    let target = block_pos(position);
    if !cells.iter().any(|cell| {
        let carrier = cell.position.0;
        carrier.x.checked_sub(position.x) == Some(face_offset.x)
            && carrier.y.checked_sub(position.y) == Some(face_offset.y)
            && carrier.z.checked_sub(position.z) == Some(face_offset.z)
    }) {
        return false;
    }
    let Some((entity, port)) = vehicle_at(world, position, selection) else {
        return false;
    };
    let Some((archive, witness)) = archive.prepare(raw, &cells) else {
        return false;
    };
    let destination = if archive.is_some() || witness.is_some() {
        MixedDestination::GuardedEntities(&cells)
    } else {
        MixedDestination::Entities(&cells)
    };
    let actor = entity.get_entity();
    let bounds = BoundingBox::from_block(&target);
    let applied = with_mixed_destination(
        world,
        &[target],
        destination,
        |server, dimension, gate, checkpoints, mut edits, content| {
            let Some(_motion) = actor.try_checkpoint_mutation() else {
                return false;
            };
            if checkpoints
                .first()
                .and_then(BlockCellCheckpoint::snapshot)
                .is_none_or(|cell| cell.state.as_u32() != selection.state)
                || vehicle(world, &bounds, entity.as_ref()).is_none()
            {
                return false;
            }
            let Some((entity, record)) = records::checkpoint_root(server, world, gate, actor)
            else {
                return false;
            };
            let mut storage = EntityContentStorage { entity, content };
            edits.extend(archive);
            port.container.try_update_inventory(&mut |current, trial| {
                let Some(edit) = vehicle_edit(
                    &port,
                    storage.entity.id,
                    dimension,
                    &record,
                    slot as usize,
                    &expected,
                    if insert {
                        NativeDelta::Insert(&moved)
                    } else {
                        NativeDelta::Extract(&moved)
                    },
                    (current, trial),
                ) else {
                    return false;
                };
                edits.push(edit);
                commit_native_edits(
                    world,
                    std::mem::take(&mut edits),
                    &mut storage,
                    witness.as_ref(),
                )
            })
        },
    );
    if applied {
        port.container.mark_dirty();
    }
    applied
}

#[allow(clippy::too_many_arguments)]
fn vehicle_edit(
    port: &Handler,
    id: uuid::Uuid,
    dimension: &str,
    record: &NbtCompound,
    slot: usize,
    expected: &ItemStack,
    delta: NativeDelta<'_>,
    (current, trial): (&[ItemStack], &mut [ItemStack]),
) -> Option<Edit> {
    // Compare all live vanilla slots against the durable preimage before editing any.
    if record.get_list("Items")? != items(current).as_slice()
        || !match delta {
            NativeDelta::Insert(moved) => super::archive_insert::insert_delta(
                port, slot, expected, moved, current, trial, false,
            ),
            NativeDelta::Extract(moved) => {
                expected.are_items_and_components_equal(moved)
                    && super::archive_insert::extract_delta(
                        port,
                        slot,
                        expected,
                        moved.item_count,
                        current,
                        trial,
                    )
            }
            NativeDelta::Replace(_) | NativeDelta::Batch(..) | NativeDelta::RawWear => false,
        }
    {
        return None;
    }
    let mut next = record.clone();
    next.put("Items", NbtTag::List(items(trial)));
    Some(Edit {
        target: super::Target::Entity(id),
        before: Some(records::encode(dimension, id, record)?),
        after: Some(records::encode(dimension, id, &next)?),
    })
}
