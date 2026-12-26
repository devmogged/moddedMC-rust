//! Stable block identity and complete, canonical block-entity NBT images.

use moddedmc_api::abi;
use pumpkin_core::{
    block::entities::campfire::CampfireBlockEntity,
    entity::{EntityBase, player::Player},
    server::Server,
    world::{BlockCellCheckpoint, BlockCellSnapshot, BlockEntityTickCheckpoint, World},
};
use pumpkin_data::{Block, BlockStateId, item_stack::ItemStack};
use pumpkin_nbt::{Nbt, compound::NbtCompound};
use pumpkin_util::math::position::BlockPos;
use pumpkin_world::{
    block::BlockStateCodec,
    chunk::io::Dirtiable,
    level::SyncChunk,
    tick::{ScheduledTick, TickPriority, order},
};
use std::{
    collections::{HashMap, HashSet},
    future::Future,
    path::Path,
    sync::Arc,
};

use super::{Edit, ReplayError, Storage, Target};

pub fn wait<T>(server: &Server, future: impl Future<Output = T>) -> T {
    let run = || server.runtime.block_on(future);
    if tokio::runtime::Handle::try_current().is_ok() {
        tokio::task::block_in_place(run)
    } else {
        run()
    }
}

pub(super) fn world_for(
    server: &Server,
    root: &Path,
    dimension: &str,
) -> Result<Arc<World>, ReplayError> {
    let worlds = server.worlds.load();
    let mut matching = worlds.iter().filter(|world| {
        world.level.level_folder.root_folder == root
            && crate::menu_checkpoint::dimension_key(world).as_deref() == Some(dimension)
    });
    let world = matching.next().ok_or(ReplayError::Unavailable)?;
    if matching.next().is_some() {
        return Err(ReplayError::Stale);
    }
    Ok(world.clone())
}

fn decode(pos: [i32; 3], bytes: &[u8]) -> Option<NbtCompound> {
    let tag = crate::content::read_nbt(bytes)?;
    if tag.get_string("id")?.is_empty()
        || [tag.get_int("x")?, tag.get_int("y")?, tag.get_int("z")?] != pos
        || Nbt::from(tag.clone()).write_canonical().as_ref() != bytes
    {
        return None;
    }
    Some(tag)
}

pub struct BlockStorage<'a> {
    pub server: &'a Server,
    pub root: &'a Path,
}

impl Storage for BlockStorage<'_> {
    fn read(&mut self, target: &Target) -> Result<Option<Vec<u8>>, ReplayError> {
        let Target::Block { dimension, pos } = target else {
            return Err(ReplayError::Unavailable);
        };
        let world = world_for(self.server, self.root, dimension)?;
        let image = wait(
            self.server,
            world.durable_block_entity_image(BlockPos::new(pos[0], pos[1], pos[2])),
        )
        .map_err(|_| ReplayError::Unavailable)?;
        image
            .map(|tag| {
                let bytes = Nbt::from(tag).write_canonical().to_vec();
                decode(*pos, &bytes).ok_or(ReplayError::Stale)?;
                Ok(bytes)
            })
            .transpose()
    }

    fn apply(&mut self, edit: &Edit) -> Result<(), ReplayError> {
        let Target::Block { dimension, pos } = &edit.target else {
            return Err(ReplayError::Unavailable);
        };
        let before = edit
            .before
            .as_deref()
            .and_then(|bytes| decode(*pos, bytes))
            .ok_or(ReplayError::Stale)?;
        let after = edit
            .after
            .as_deref()
            .and_then(|bytes| decode(*pos, bytes))
            .ok_or(ReplayError::Stale)?;
        if before.get_string("id") != after.get_string("id") {
            return Err(ReplayError::Stale);
        }
        let world = world_for(self.server, self.root, dimension)?;
        wait(
            self.server,
            world.durable_replace_block_entity(
                BlockPos::new(pos[0], pos[1], pos[2]),
                &before,
                &after,
            ),
        )
        .map_err(|_| ReplayError::Unavailable)
    }
}

/// Durable state names/properties rather than session-local registry IDs.
/// A cell always exists within a saved chunk; an empty block entity is not
/// an absent participant. Entity images must belong to registered content or
/// an explicitly replayable native block-entity kind.
#[derive(Clone, Debug, PartialEq)]
struct CellImage {
    state: BlockStateId,
    entity: Option<NbtCompound>,
}

impl CellImage {
    fn encode(&self, pos: [i32; 3]) -> Option<Vec<u8>> {
        self.encode_cell(pos, false)
    }

    fn encode_for(&self, target: &Target, pos: [i32; 3]) -> Option<Vec<u8>> {
        self.encode_cell(pos, matches!(target, Target::FluidCell { .. }))
    }

    fn encode_cell(&self, pos: [i32; 3], campfire: bool) -> Option<Vec<u8>> {
        let expected_entity =
            pumpkin_data::content::state(self.state.as_u32()).and_then(|entry| entry.entity);
        match &self.entity {
            Some(entity) => {
                if !(expected_entity.is_some() && entity.get_string("id") == expected_entity
                    || pumpkin_core::block::entities::valid_journaled_vanilla_entity(
                        self.state,
                        BlockPos::new(pos[0], pos[1], pos[2]),
                        entity,
                    )
                    || (campfire || CampfireBlockEntity::is_campfire(self.state))
                        && CampfireBlockEntity::valid_waterlogging_image(
                        self.state,
                        BlockPos::new(pos[0], pos[1], pos[2]),
                        entity,
                    )
                    || pumpkin_core::block::entities::jukebox::JukeboxBlockEntity::valid_record_image(
                        self.state,
                        BlockPos::new(pos[0], pos[1], pos[2]),
                        entity,
                    ))
                    || entity.get("PumpkinCustomData").is_some()
                    || entity.get("BukkitValues").is_some()
                    || [
                        entity.get_int("x")?,
                        entity.get_int("y")?,
                        entity.get_int("z")?,
                    ] != pos
                {
                    return None;
                }
            }
            None if self.state.to_state().has_block_entity() || expected_entity.is_some() => {
                return None;
            }
            None => {}
        }
        let mut tag = NbtCompound::new();
        tag.put_compound("state", BlockStateCodec::state_to_nbt(self.state));
        if let Some(entity) = &self.entity {
            tag.put_compound("entity", entity.clone());
        }
        Some(Nbt::from(tag).write_canonical().to_vec())
    }

    fn decode(pos: [i32; 3], bytes: &[u8]) -> Option<Self> {
        Self::decode_cell(pos, bytes, false)
    }

    fn decode_for(target: &Target, pos: [i32; 3], bytes: &[u8]) -> Option<Self> {
        Self::decode_cell(pos, bytes, matches!(target, Target::FluidCell { .. }))
    }

    fn decode_cell(pos: [i32; 3], bytes: &[u8], campfire: bool) -> Option<Self> {
        let tag = crate::content::read_nbt(bytes)?;
        let state = BlockStateCodec::state_from_nbt(tag.get_compound("state")?)?;
        let image = Self {
            state,
            entity: tag.get_compound("entity").cloned(),
        };
        (image.encode_cell(pos, campfire)?.as_slice() == bytes).then_some(image)
    }

    fn read_chunk(chunk: &SyncChunk, pos: BlockPos) -> Option<Self> {
        let (_, relative) = pos.chunk_and_chunk_relative_position();
        Some(Self {
            state: chunk.section.get_block_absolute_y(
                relative.x as usize,
                relative.y,
                relative.z as usize,
            )?,
            entity: chunk.pending_block_entities.lock().ok()?.get(&pos).cloned(),
        })
    }
}

/// Pair a live cell with the other journal participants. Every read remains
/// under the pinned world checkpoint; the preimage is flushed before staging.
pub struct LiveCellStorage<'a, 'b, S> {
    server: &'a Server,
    checkpoint: &'a mut BlockCellCheckpoint<'b>,
    target: Target,
    expected: BlockCellSnapshot,
    other: S,
}

impl<'a, 'b, S: Storage> LiveCellStorage<'a, 'b, S> {
    #[allow(clippy::too_many_arguments)]
    pub fn prepare(
        server: &'a Server,
        checkpoint: &'a mut BlockCellCheckpoint<'b>,
        dimension: String,
        pos: [i32; 3],
        expected: BlockCellSnapshot,
        state: BlockStateId,
        entity: Option<NbtCompound>,
        other: S,
    ) -> Option<(Self, Option<Edit>)> {
        if checkpoint.snapshot().as_ref() != Some(&expected) {
            return None;
        }
        let before = CellImage {
            state: expected.state,
            entity: expected.entity.clone(),
        }
        .encode(pos)?;
        let after = CellImage { state, entity }.encode(pos)?;
        wait(server, checkpoint.flush()).ok()?;
        let target = Target::Cell { dimension, pos };
        let edit = (before != after).then(|| Edit {
            target: target.clone(),
            before: Some(before),
            after: Some(after),
        });
        Some((
            Self {
                server,
                checkpoint,
                target,
                expected,
                other,
            },
            edit,
        ))
    }
}

impl<S: Storage> Storage for LiveCellStorage<'_, '_, S> {
    fn read(&mut self, target: &Target) -> Result<Option<Vec<u8>>, ReplayError> {
        if target != &self.target {
            return self.other.read(target);
        }
        let Target::Cell { pos, .. } = target else {
            return Err(ReplayError::Stale);
        };
        let snapshot = self.checkpoint.snapshot().ok_or(ReplayError::Unavailable)?;
        CellImage {
            state: snapshot.state,
            entity: snapshot.entity,
        }
        .encode(*pos)
        .map(Some)
        .ok_or(ReplayError::Stale)
    }

    fn apply(&mut self, edit: &Edit) -> Result<(), ReplayError> {
        if edit.target != self.target {
            return self.other.apply(edit);
        }
        let Target::Cell { pos, .. } = &edit.target else {
            return Err(ReplayError::Stale);
        };
        let before = edit
            .before
            .as_deref()
            .and_then(|bytes| CellImage::decode(*pos, bytes))
            .ok_or(ReplayError::Stale)?;
        let after = edit
            .after
            .as_deref()
            .and_then(|bytes| CellImage::decode(*pos, bytes))
            .ok_or(ReplayError::Stale)?;
        if before.state != self.expected.state
            || before.entity != self.expected.entity
            || !self
                .checkpoint
                .replace(&self.expected, after.state, after.entity.as_ref())
        {
            return Err(ReplayError::Stale);
        }
        wait(self.server, self.checkpoint.flush()).map_err(|_| ReplayError::Unavailable)
    }
}

/// Exact preimage and replacement of a loaded registered content block entity.
#[derive(Clone)]
pub struct ContentEntitySettlement {
    pub position: BlockPos,
    pub expected: BlockCellSnapshot,
    pub replacement: NbtCompound,
}

/// A placed consumable uses physical edits or an archive debit with read-only cells.
pub struct ConsumableSource {
    pub cells: Vec<ContentEntitySettlement>,
    pub archive: Option<Edit>,
}

impl ConsumableSource {
    pub fn with_fenced(
        self,
        world: &World,
        gate: &tokio::sync::MutexGuard<'_, ()>,
        operation: impl FnOnce(&Server, Vec<Edit>, &mut dyn Storage) -> bool,
    ) -> bool {
        let destination = if self.archive.is_some() {
            MixedDestination::GuardedEntities(&self.cells)
        } else {
            MixedDestination::Entities(&self.cells)
        };
        with_fenced_destination(
            world,
            gate,
            &[],
            destination,
            |server, _, _, _, mut edits, storage| {
                edits.extend(self.archive);
                operation(server, edits, storage)
            },
        )
        .is_some_and(|(applied, changes)| {
            debug_assert!(changes.is_empty());
            applied
        })
    }
}

pub static MULTI_ENTITY_CAS: abi::MultiEntityCasV1Archive = abi::MultiEntityCasV1Archive {
    base: abi::MultiEntityCasV1 {
        size: size_of::<abi::MultiEntityCasV1Archive>(),
        compare: compare_entities,
    },
    compare_archive: compare_entities_archive,
};

pub static MULTI_ENTITY_CAS_V2: abi::MultiEntityCasV2Removal =
    multi_entity_cas_v2(size_of::<abi::MultiEntityCasV2Removal>());

pub static MULTI_ENTITY_CAS_V3: abi::MultiEntityCasV3 = abi::MultiEntityCasV3 {
    base: multi_entity_cas_v2(size_of::<abi::MultiEntityCasV3>()),
    compare_player_output: crate::player_transactions::compare_player_output,
};

pub static MULTI_ENTITY_CAS_V4: abi::MultiEntityCasV4 =
    multi_entity_cas_v4(size_of::<abi::MultiEntityCasV4>());

pub static MULTI_ENTITY_CAS_V5: abi::MultiEntityCasV5 =
    multi_entity_cas_v5(size_of::<abi::MultiEntityCasV5>());

pub static MULTI_ENTITY_CAS_V6: abi::MultiEntityCasV6 =
    multi_entity_cas_v6(size_of::<abi::MultiEntityCasV6>());

pub static MULTI_ENTITY_CAS_V7: abi::MultiEntityCasV7 =
    multi_entity_cas_v7(size_of::<abi::MultiEntityCasV7>());
pub static MULTI_ENTITY_CAS_V8: abi::MultiEntityCasV8 =
    multi_entity_cas_v8(size_of::<abi::MultiEntityCasV8>());

pub static MULTI_ENTITY_CAS_V9: abi::MultiEntityCasV9 =
    multi_entity_cas_v9(size_of::<abi::MultiEntityCasV9>());

pub static MULTI_ENTITY_CAS_V10: abi::MultiEntityCasV10 =
    multi_entity_cas_v10(size_of::<abi::MultiEntityCasV10>());

pub static MULTI_ENTITY_CAS_V11: abi::MultiEntityCasV11 =
    multi_entity_cas_v11(size_of::<abi::MultiEntityCasV11>());
pub static MULTI_ENTITY_CAS_V12: abi::MultiEntityCasV12 =
    multi_entity_cas_v12(size_of::<abi::MultiEntityCasV12>());
pub static MULTI_ENTITY_CAS_V13: abi::MultiEntityCasV13 = abi::MultiEntityCasV13 {
    base: multi_entity_cas_v12(size_of::<abi::MultiEntityCasV13>()),
    allow_menu_offhand: crate::inventory_menu::allow_menu_offhand,
    action_menu_offhand: crate::inventory_menu::action_menu_offhand,
    compare_menu_offhand_debit: crate::player_transactions::menu_cells::compare_menu_offhand_debit,
};

const fn multi_entity_cas_v12(size: usize) -> abi::MultiEntityCasV12 {
    abi::MultiEntityCasV12 {
        base: multi_entity_cas_v11(size),
        allow_menu_cursor_debit: crate::inventory_menu::allow_menu_cursor_debit,
        action_cursor_debit_ticket: crate::inventory_menu::action_cursor_debit_ticket,
        compare_menu_cursor_debit:
            crate::player_transactions::menu_cells::compare_menu_cursor_debit,
    }
}

const fn multi_entity_cas_v11(size: usize) -> abi::MultiEntityCasV11 {
    abi::MultiEntityCasV11 {
        base: multi_entity_cas_v10(size),
        action_hotbar_debit_ticket: crate::inventory_menu::action_hotbar_debit_ticket,
        compare_menu_hotbar_debit:
            crate::player_transactions::menu_cells::compare_menu_hotbar_debit,
    }
}

const fn multi_entity_cas_v10(size: usize) -> abi::MultiEntityCasV10 {
    abi::MultiEntityCasV10 {
        base: multi_entity_cas_v9(size),
        compare_guarded_archive_pair,
    }
}

const fn multi_entity_cas_v9(size: usize) -> abi::MultiEntityCasV9 {
    abi::MultiEntityCasV9 {
        base: multi_entity_cas_v8(size),
        compare_catalogue_overflow:
            crate::player_transactions::menu_cells::compare_catalogue_overflow,
    }
}

const fn multi_entity_cas_v8(size: usize) -> abi::MultiEntityCasV8 {
    abi::MultiEntityCasV8 {
        base: multi_entity_cas_v7(size),
        compare_catalogue_menu: crate::player_transactions::menu_cells::compare_catalogue_menu,
    }
}

const fn multi_entity_cas_v7(size: usize) -> abi::MultiEntityCasV7 {
    abi::MultiEntityCasV7 {
        base: multi_entity_cas_v6(size),
        compare_menu_player: crate::player_transactions::menu_cells::compare_menu_player,
    }
}

const fn multi_entity_cas_v6(size: usize) -> abi::MultiEntityCasV6 {
    abi::MultiEntityCasV6 {
        base: multi_entity_cas_v5(size),
        compare_output: compare_entity_output,
    }
}

const fn multi_entity_cas_v5(size: usize) -> abi::MultiEntityCasV5 {
    abi::MultiEntityCasV5 {
        base: multi_entity_cas_v4(size),
        compare_menu: crate::player_transactions::menu_cells::compare_menu,
    }
}

const fn multi_entity_cas_v4(size: usize) -> abi::MultiEntityCasV4 {
    abi::MultiEntityCasV4 {
        base: abi::MultiEntityCasV3 {
            base: multi_entity_cas_v2(size),
            compare_player_output: crate::player_transactions::compare_player_output,
        },
        compare_player_cells: crate::player_transactions::compare_player_cells,
    }
}

pub static ADMITTED_CELL_PLACEMENT: abi::AdmittedCellPlacementV1 = abi::AdmittedCellPlacementV1 {
    size: size_of::<abi::AdmittedCellPlacementV1>(),
    place_player: crate::player_transactions::compare_player_admitted_placement,
};

pub static ADMITTED_CELL_PLACEMENT_V2: abi::AdmittedCellPlacementV2 =
    abi::AdmittedCellPlacementV2 {
        base: abi::AdmittedCellPlacementV1 {
            size: size_of::<abi::AdmittedCellPlacementV2>(),
            place_player: crate::player_transactions::compare_player_admitted_placement,
        },
        remove_archived: crate::player_transactions::compare_player_archived_removal,
    };

pub static ADMITTED_CELL_PLACEMENT_V3: abi::AdmittedCellPlacementV3 =
    abi::AdmittedCellPlacementV3 {
        base: abi::AdmittedCellPlacementV2 {
            base: abi::AdmittedCellPlacementV1 {
                size: size_of::<abi::AdmittedCellPlacementV3>(),
                place_player: crate::player_transactions::compare_player_admitted_placement,
            },
            remove_archived: crate::player_transactions::compare_player_archived_removal,
        },
        place_plain: crate::player_transactions::place_plain_player_block,
    };

pub static ADMITTED_CELL_PLACEMENT_V4: abi::AdmittedCellPlacementV4 =
    abi::AdmittedCellPlacementV4 {
        base: abi::AdmittedCellPlacementV3 {
            base: abi::AdmittedCellPlacementV2 {
                base: abi::AdmittedCellPlacementV1 {
                    size: size_of::<abi::AdmittedCellPlacementV4>(),
                    place_player: crate::player_transactions::compare_player_admitted_placement,
                },
                remove_archived: crate::player_transactions::compare_player_archived_removal,
            },
            place_plain: crate::player_transactions::place_plain_player_block,
        },
        overwrite_creative_plain: crate::player_transactions::overwrite_creative_plain_player_block,
    };

const fn multi_entity_cas_v2(size: usize) -> abi::MultiEntityCasV2Removal {
    abi::MultiEntityCasV2Removal {
        base: abi::MultiEntityCasV2Replacement {
            base: abi::MultiEntityCasV2Placement {
                base: abi::MultiEntityCasV2 {
                    size,
                    compare: compare_entities,
                    compare_archive: compare_entities_archive,
                    compare_player: crate::player_transactions::compare_multi_cells,
                },
                place_player: crate::player_transactions::compare_player_placement,
            },
            replace_player: crate::player_transactions::compare_player_replacement,
        },
        remove_player: crate::player_transactions::compare_player_removal,
    }
}

pub fn decode_guard(guard: &abi::OutputCellGuard) -> Option<ContentEntitySettlement> {
    decode_participant(&abi::ContentEntityEdit {
        position: guard.position,
        state: guard.state,
        incarnation: guard.incarnation,
        expected: guard.expected,
        replacement: guard.expected,
    })
}

pub fn decode_participant(edit: &abi::ContentEntityEdit) -> Option<ContentEntitySettlement> {
    if edit.incarnation == 0 {
        return None;
    }
    Some(ContentEntitySettlement {
        position: BlockPos::new(edit.position.x, edit.position.y, edit.position.z),
        expected: BlockCellSnapshot {
            state: BlockStateId::from_runtime_id(edit.state)?,
            incarnation: edit.incarnation,
            entity: Some(crate::block_output::optional_entity(edit.expected)??),
        },
        replacement: crate::block_output::optional_entity(edit.replacement)??,
    })
}

unsafe extern "C" fn compare_entity_output(
    raw: abi::WorldRef,
    entities: *const abi::ContentEntityEdit,
    count: usize,
    drops: *const abi::Str,
    drop_count: usize,
    position: abi::Vec3,
    velocity: abi::Vec3,
) -> bool {
    if drop_count == 0 {
        // SAFETY: the caller lends the same world and participant slice as v1.
        return unsafe { compare_entities(raw, entities, count) };
    }
    if raw.is_null()
        || entities.is_null()
        || drops.is_null()
        || !(1..=abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS).contains(&count)
        || drop_count > abi::MAX_BLOCK_BREAK_DROPS
        || crate::saved_data::external_checkpoint().is_some()
    {
        return false;
    }
    // SAFETY: the caller lends a live world and both bounded arrays for this call.
    let (Some(world), entities, drops) = (unsafe {
        (
            crate::content::world(raw),
            std::slice::from_raw_parts(entities, count),
            std::slice::from_raw_parts(drops, drop_count),
        )
    }) else {
        return false;
    };
    let Some(cells) = entities
        .iter()
        .map(decode_participant)
        .collect::<Option<Vec<_>>>()
    else {
        return false;
    };
    if cells
        .iter()
        .all(|cell| cell.expected.entity.as_ref() == Some(&cell.replacement))
    {
        return false;
    }
    let Some(plans) = crate::block_output::positioned_drop_plans(world, position, velocity, drops)
    else {
        return false;
    };
    let Some(outputs) = plans
        .iter()
        .map(crate::player_transactions::publication)
        .collect::<Option<Vec<_>>>()
    else {
        return false;
    };
    settle_content_entities_with(world, &cells, outputs, None, Settlement::Normal, || {}).is_ok()
}

unsafe extern "C" fn compare_entities(
    raw: abi::WorldRef,
    entities: *const abi::ContentEntityEdit,
    count: usize,
) -> bool {
    if raw.is_null()
        || entities.is_null()
        || !(1..=abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS).contains(&count)
    {
        return false;
    }
    // SAFETY: the ABI borrows a live world and count initialized descriptors for this call.
    let (Some(world), entities) = (unsafe {
        (
            crate::content::world(raw),
            std::slice::from_raw_parts(entities, count),
        )
    }) else {
        return false;
    };
    let Some(cells) = entities
        .iter()
        .map(decode_participant)
        .collect::<Option<Vec<_>>>()
    else {
        return false;
    };
    settle_content_entities(world, &cells).is_ok()
}

unsafe extern "C" fn compare_entities_archive(
    raw: abi::WorldRef,
    entities: *const abi::ContentEntityEdit,
    count: usize,
    archive: *const abi::OutputArchiveEdit,
) -> bool {
    if raw.is_null()
        || entities.is_null()
        || archive.is_null()
        || !(1..=abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS).contains(&count)
    {
        return false;
    }
    // SAFETY: the ABI borrows the world and initialized descriptors for this call.
    let (Some(world), entities, archive) = (unsafe {
        (
            crate::content::world(raw),
            std::slice::from_raw_parts(entities, count),
            &*archive,
        )
    }) else {
        return false;
    };
    let Some(cells) = entities
        .iter()
        .map(decode_participant)
        .collect::<Option<Vec<_>>>()
    else {
        return false;
    };
    let Some(archive) = crate::block_output::archive_edit(archive) else {
        return false;
    };
    settle_content_entities_with_archive(world, &cells, Some(archive)).is_ok()
}

struct ArchivedPort {
    state: BlockStateId,
    guards: Vec<ContentEntitySettlement>,
    archive: Edit,
}

fn decode_archived_port(raw: &abi::GuardedArchivePort) -> Option<ArchivedPort> {
    if raw.guards.is_null()
        || !(1..abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS).contains(&raw.guard_count)
    {
        return None;
    }
    // SAFETY: the owner lends the bounded initialized guards and archive for the call.
    let (guards, archive) = unsafe {
        (
            std::slice::from_raw_parts(raw.guards, raw.guard_count),
            raw.archive.as_ref()?,
        )
    };
    if !archive.expected_present || archive.expected.len == 0 || archive.replacement.len == 0 {
        return None;
    }
    let guards = guards
        .iter()
        .map(decode_participant)
        .collect::<Option<Vec<_>>>()?;
    let port = crate::content::block_pos(raw.port);
    let state = guards
        .iter()
        .find(|guard| guard.position == port)?
        .expected
        .state;
    let owner = crate::content::block_owner(state.to_block())?;
    if guards.iter().any(|guard| {
        guard.expected.entity.as_ref() != Some(&guard.replacement)
            || crate::content::block_owner(guard.expected.state.to_block()) != Some(owner)
    }) {
        return None;
    }
    let archive = crate::block_output::archive_edit(archive)?;
    let Target::Archive(name) = &archive.target else {
        return None;
    };
    (name
        .split_once(':')
        .is_some_and(|(namespace, _)| namespace == owner))
    .then_some(ArchivedPort {
        state,
        guards,
        archive,
    })
}

unsafe extern "C" fn compare_guarded_archive_pair(
    raw: abi::WorldRef,
    source: *const abi::GuardedArchivePort,
    target: *const abi::GuardedArchivePort,
) -> bool {
    // SAFETY: the descriptors and world are borrowed only for this synchronous settlement.
    let (Some(world), Some(source), Some(target)) = (
        unsafe { crate::content::world(raw) },
        unsafe { source.as_ref() },
        unsafe { target.as_ref() },
    ) else {
        return false;
    };
    if !crate::content::in_world_tick(raw)
        || source.port == target.port
        || source.guard_count.saturating_add(target.guard_count)
            > abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS
    {
        return false;
    }
    let (Some(mut source), Some(target)) =
        (decode_archived_port(source), decode_archived_port(target))
    else {
        return false;
    };
    if source.archive.target == target.archive.target
        || ![source.state, target.state]
            .into_iter()
            .any(|state| crate::content::owns_block_in_tick(raw, state))
    {
        return false;
    }
    source.guards.extend(target.guards);
    settle_content_entities_with(
        world,
        &source.guards,
        [source.archive, target.archive],
        None,
        Settlement::Normal,
        || {},
    )
    .is_ok()
}

fn settlement_edits(
    dimension: &str,
    cells: &[ContentEntitySettlement],
) -> Result<Vec<Edit>, ReplayError> {
    if !(1..=abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS).contains(&cells.len()) {
        return Err(ReplayError::Stale);
    }
    let mut edits = Vec::new();
    for (index, cell) in cells.iter().enumerate() {
        if cell.expected.incarnation == 0
            || cell.expected.entity.is_none()
            || cells[..index]
                .iter()
                .any(|other| other.position == cell.position)
        {
            return Err(ReplayError::Stale);
        }
        let pos = [cell.position.0.x, cell.position.0.y, cell.position.0.z];
        let before = CellImage {
            state: cell.expected.state,
            entity: cell.expected.entity.clone(),
        }
        .encode(pos)
        .ok_or(ReplayError::Stale)?;
        let after = CellImage {
            state: cell.expected.state,
            entity: Some(cell.replacement.clone()),
        }
        .encode(pos)
        .ok_or(ReplayError::Stale)?;
        if before != after {
            edits.push(Edit {
                target: Target::Cell {
                    dimension: dimension.to_owned(),
                    pos,
                },
                before: Some(before),
                after: Some(after),
            });
        }
    }
    Ok(edits)
}

pub const fn player_participant(player: uuid::Uuid, before: Vec<u8>, after: Vec<u8>) -> Edit {
    Edit {
        target: Target::Player(player),
        before: Some(before),
        after: Some(after),
    }
}

struct MultiCellStorage<'a, 'b> {
    server: &'a Server,
    checkpoints: &'a mut [BlockCellCheckpoint<'b>],
    dimension: &'a str,
    cells: &'a [CellSettlement],
    fluid: Option<FluidDestination<'a>>,
    mounted: Option<MountedChunks>,
}

struct MountedChunks {
    cells: HashMap<BlockPos, usize>,
    dirty: HashMap<[i32; 2], usize>,
}

const fn chunk_key(position: BlockPos) -> [i32; 2] {
    let chunk = position.chunk_position();
    [chunk.x, chunk.y]
}

struct FluidDestination<'a> {
    world: &'a World,
    position: BlockPos,
    chunk: SyncChunk,
}

/// Seed the source's native flowing family in the same chunk as its saved
/// postimage. The family-specific delay and deduplication also apply on replay.
fn fluid_transition(
    target: &Target,
    before: BlockStateId,
    before_entity: Option<&NbtCompound>,
    after: &CellImage,
) -> Option<bool> {
    let plain = before_entity.is_none() && after.entity.is_none();
    match target {
        Target::FluidCell { .. } => Some(
            crate::fluid_world::admitted_machine_source(before, after.state)
                && (plain
                    || before_entity.is_some()
                        && before_entity == after.entity.as_ref()
                        && CampfireBlockEntity::waterlogged_state(before) == Some(after.state)),
        ),
        Target::BucketCell { .. } => {
            Some(plain && crate::fluid_world::archive_bucket::admitted(before, after.state))
        }
        _ => None,
    }
}

fn seed_transition_tick(
    world: &World,
    position: BlockPos,
    chunk: &SyncChunk,
    before: BlockStateId,
    after: BlockStateId,
) {
    // Ordinary pickup of a plain source does not schedule an empty fluid. A
    // drained slab schedules the same native water tick as the vanilla bucket.
    if after == BlockStateId::AIR {
        return;
    }
    let (source, _) = pumpkin_data::fluid::Fluid::fluid_state_of(after);
    // Native LiquidBlockContainer.placeLiquid schedules water itself after
    // five ticks. A plain source seeds its dimension-specific flowing family.
    let (fluid, delay) = if after.is_waterlogged()
        || (before.is_waterlogged() && before.to_block() == after.to_block())
    {
        (&pumpkin_data::fluid::Fluid::WATER, 5)
    } else {
        let fluid = source.to_flowing();
        (fluid, fluid.flow_in(world.dimension.fast_lava).tick_delay)
    };
    if chunk.fluid_ticks.is_scheduled(position, fluid) {
        return;
    }
    let order =
        order::next_entity_order().unwrap_or_else(|| world.level.reserve_entity_tick_orders(1));
    chunk.fluid_ticks.schedule_tick(
        &ScheduledTick {
            position,
            value: fluid,
            delay: i32::from(delay),
            priority: TickPriority::Normal,
        },
        order,
    );
    chunk.mark_dirty(true);
}

/// Exact persistent cell transition. The content-entity API maps its
/// participants to this internal representation without changing their state.
#[derive(Clone)]
pub struct CellSettlement {
    position: BlockPos,
    expected: BlockCellSnapshot,
    replacement: CellImage,
}

pub fn decode_replacement(edit: &abi::OutputCellEdit) -> Option<CellSettlement> {
    let before = BlockStateId::from_runtime_id(edit.state)?;
    let after = BlockStateId::from_runtime_id(edit.replacement_state)?;
    if before == after || before.is_vanilla() || after.is_vanilla() {
        return None;
    }
    decode_cell(edit, before, after)
}

pub fn decode_output_cell(
    world: &World,
    player: &Player,
    edit: &abi::OutputCellEdit,
) -> Option<CellSettlement> {
    decode_output_cell_inner(world, player, edit, false)
}

pub fn decode_growth_cell(
    world: &World,
    player: &Player,
    edit: &abi::OutputCellEdit,
) -> Option<CellSettlement> {
    decode_output_cell_inner(world, player, edit, true)
}

fn decode_output_cell_inner(
    world: &World,
    player: &Player,
    edit: &abi::OutputCellEdit,
    allow_unchanged: bool,
) -> Option<CellSettlement> {
    use pumpkin_core::block::registry::player_block_allowed;
    let before = BlockStateId::from_runtime_id(edit.state)?;
    let after = BlockStateId::from_runtime_id(edit.replacement_state)?;
    let cell = decode_cell(edit, before, after)?;
    if pumpkin_core::world::is_protected_cell(before)
        || pumpkin_core::world::is_protected_cell(after)
        || world.is_in_spawn_protection(player, &cell.position)
        || !crate::lock(&world.worldborder).contains_block(edit.position.x, edit.position.z)
        || (!allow_unchanged && before == after && cell.expected.entity == cell.replacement.entity)
        || (!before.to_state().is_air()
            && !player_block_allowed(world, player, cell.position, before, false))
        || (!after.to_state().is_air()
            && !player_block_allowed(world, player, cell.position, after, true))
    {
        return None;
    }
    Some(cell)
}

fn decode_cell(
    edit: &abi::OutputCellEdit,
    before: BlockStateId,
    after: BlockStateId,
) -> Option<CellSettlement> {
    let original = crate::block_output::optional_entity(edit.expected)?;
    if (edit.incarnation == 0) != original.is_none() {
        return None;
    }
    let replacement = crate::block_output::optional_entity(edit.replacement)?;
    Some(CellSettlement {
        position: crate::content::block_pos(edit.position),
        expected: BlockCellSnapshot {
            state: before,
            incarnation: edit.incarnation,
            entity: original,
        },
        replacement: CellImage {
            state: after,
            entity: replacement,
        },
    })
}

/// Decode a bounded marked-cart cargo edit. A native block entity supplies full
/// NBT and zero incarnation, unlike a registered content block entity.
pub fn decode_mounted_cell(
    edit: &abi::OutputCellEdit,
    before: BlockStateId,
    after: BlockStateId,
) -> Option<CellSettlement> {
    let original = crate::block_output::optional_entity(edit.expected)?;
    if before.is_vanilla() {
        if edit.incarnation != 0 {
            return None;
        }
    } else if (edit.incarnation == 0) != original.is_none() {
        return None;
    }
    let replacement = crate::block_output::optional_entity(edit.replacement)?;
    // Native cargo admits only an exact unborrowed Barrel or private
    // Dispenser/Dropper inventory, not arbitrary block entity payloads.
    if (before.is_vanilla()
        && original.is_some()
        && !mounted_native_inventory(before, original.as_ref()))
        || (after.is_vanilla()
            && replacement.is_some()
            && !mounted_native_inventory(after, replacement.as_ref()))
    {
        return None;
    }
    Some(CellSettlement {
        position: crate::content::block_pos(edit.position),
        expected: BlockCellSnapshot {
            state: before,
            incarnation: edit.incarnation,
            entity: original,
        },
        replacement: CellImage {
            state: after,
            entity: replacement,
        },
    })
}

fn mounted_native_inventory(state: BlockStateId, image: Option<&NbtCompound>) -> bool {
    let block = Block::from_state_id(state);
    let id = if block == &Block::BARREL {
        "minecraft:barrel"
    } else if block == &Block::DISPENSER {
        "minecraft:dispenser"
    } else if block == &Block::DROPPER {
        "minecraft:dropper"
    } else {
        return false;
    };
    image.is_some_and(|image| {
        image.get_string("id") == Some(id)
            && [
                "lock",
                "LootTable",
                "LootTableSeed",
                "PumpkinCustomData",
                "BukkitValues",
            ]
            .iter()
            .all(|key| image.get(key).is_none())
    })
}

/// Settle one exact mount or release with an already-persisted owned archive.
/// Cargo has no entity/item publications or absent/archive initialization.
pub fn settle_mounted_cargo(
    world: &World,
    gate: &tokio::sync::MutexGuard<'_, ()>,
    cells: &[CellSettlement],
    archive: Edit,
    capture: bool,
) -> Result<Vec<pumpkin_core::world::BlockCellChange>, ReplayError> {
    let dimension = crate::menu_checkpoint::dimension_key(world).ok_or(ReplayError::Unavailable)?;
    let mut edits = vec![archive];
    let bulk = cells.len() > abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS;
    append_cell_edits(&dimension, cells, &mut edits, bulk)?;
    settle_cells(
        world,
        &dimension,
        cells,
        edits,
        false,
        None,
        Settlement::MountedCargo { gate, capture },
        || {},
    )
}

pub fn terrain_capture_cell(position: BlockPos, state: BlockStateId) -> Option<CellSettlement> {
    if state.to_state().is_air()
        || state.to_state().has_block_entity()
        || pumpkin_core::world::is_protected_cell(state)
    {
        return None;
    }
    Some(CellSettlement {
        position,
        expected: BlockCellSnapshot {
            state,
            incarnation: 0,
            entity: None,
        },
        replacement: CellImage {
            state: BlockStateId::AIR,
            entity: None,
        },
    })
}

pub fn valid_terrain_capture_edit(edit: &Edit) -> bool {
    let Target::MountedCell { pos, .. } = &edit.target else {
        return false;
    };
    let [x, y, z] = *pos;
    let Some(before) = edit
        .before
        .as_deref()
        .and_then(|bytes| CellImage::decode(*pos, bytes))
    else {
        return false;
    };
    let Some(after) = edit
        .after
        .as_deref()
        .and_then(|bytes| CellImage::decode(*pos, bytes))
    else {
        return false;
    };
    before.entity.is_none()
        && after.entity.is_none()
        && after.state == BlockStateId::AIR
        && terrain_capture_cell(BlockPos::new(x, y, z), before.state).is_some()
}

/// Same grouped physical preimages and exact durable publication, without a
/// mounted inventory or an invented mod-private transaction record.
pub fn settle_terrain_capture(
    world: &World,
    gate: &tokio::sync::MutexGuard<'_, ()>,
    cells: &[CellSettlement],
    publication: Edit,
) -> Result<Vec<pumpkin_core::world::BlockCellChange>, ReplayError> {
    let dimension = crate::menu_checkpoint::dimension_key(world).ok_or(ReplayError::Unavailable)?;
    let mut edits = Vec::with_capacity(cells.len() + 1);
    edits.push(publication);
    append_cell_edits(&dimension, cells, &mut edits, true)?;
    settle_cells(
        world,
        &dimension,
        cells,
        edits,
        false,
        None,
        Settlement::TerrainCapture(gate),
        || {},
    )
}

pub fn decode_removal(edit: &abi::OutputCellEdit) -> Option<CellSettlement> {
    decode_custom_removal(edit, false)
}

/// Block-output callbacks own the removal of protected custom cells.
pub fn decode_break_output_removal(edit: &abi::OutputCellEdit) -> Option<CellSettlement> {
    decode_custom_removal(edit, true)
}

/// Only a registered sibling of the same exact block kind may survive a split.
pub fn decode_break_survivor(
    edit: &abi::OutputCellEdit,
    clicked: BlockStateId,
) -> Option<CellSettlement> {
    let before = BlockStateId::from_runtime_id(edit.state)?;
    let after = BlockStateId::from_runtime_id(edit.replacement_state)?;
    if before.is_vanilla()
        || before.to_block().id != clicked.to_block().id
        || after.to_block().id != clicked.to_block().id
        || edit.incarnation == 0
        || edit.expected.len == 0
        || edit.replacement.len == 0
    {
        return None;
    }
    decode_cell(edit, before, after)
}

/// Fast check before using the destruction context for a loot roll. The final
/// settlement repeats the comparison for every participant under one fence.
pub fn break_preimages_match(world: &World, cells: &[CellSettlement]) -> bool {
    cells.iter().all(|cell| {
        world
            .content_entity_snapshot(&cell.position)
            .is_some_and(|(state, id, data)| {
                state == cell.expected.state
                    && id == cell.expected.incarnation
                    && cell.expected.entity.as_ref() == Some(&data)
            })
    })
}

fn decode_custom_removal(
    edit: &abi::OutputCellEdit,
    allow_protected: bool,
) -> Option<CellSettlement> {
    let before = BlockStateId::from_runtime_id(edit.state)?;
    let after = BlockStateId::from_runtime_id(edit.replacement_state)?;
    let fluid = if before.is_waterlogged() {
        pumpkin_data::Block::WATER.default_state.id
    } else {
        BlockStateId::AIR
    };
    if before.is_vanilla()
        || (!allow_protected && pumpkin_core::world::is_protected_cell(before))
        || edit.replacement.len != 0
        || after != fluid
    {
        return None;
    }
    let original = crate::block_output::optional_entity(edit.expected)?;
    if (edit.incarnation == 0) != original.is_none() {
        return None;
    }
    Some(CellSettlement {
        position: crate::content::block_pos(edit.position),
        expected: BlockCellSnapshot {
            state: before,
            incarnation: edit.incarnation,
            entity: original,
        },
        replacement: CellImage {
            state: after,
            entity: None,
        },
    })
}

pub fn settle_replacements_with_player(
    world: &World,
    cells: &[CellSettlement],
    mut edits: Vec<Edit>,
    player: &Player,
    checkpoint: crate::saved_data::ExternalCheckpoint,
    publish: impl FnOnce(),
) -> Result<Vec<pumpkin_core::world::BlockCellChange>, ReplayError> {
    let dimension = crate::menu_checkpoint::dimension_key(world).ok_or(ReplayError::Unavailable)?;
    append_cell_edits(&dimension, cells, &mut edits, false)?;
    settle_cells(
        world,
        &dimension,
        cells,
        edits,
        false,
        Some((player, checkpoint)),
        Settlement::Normal,
        publish,
    )
}

/// A growth roll can pay and drop an item without changing its source cell.
/// Keep that cell's live checkpoint pinned and compared, but never put an
/// identity transition in the published journal or write it on replay.
pub fn settle_growth_with_player(
    world: &World,
    cell: &CellSettlement,
    drops: Vec<Edit>,
    player: &Player,
    checkpoint: crate::saved_data::ExternalCheckpoint,
    publish: impl FnOnce(),
) -> Result<Vec<pumpkin_core::world::BlockCellChange>, ReplayError> {
    if cell.expected.state != cell.replacement.state {
        return settle_replacements_with_player(
            world,
            std::slice::from_ref(cell),
            drops,
            player,
            checkpoint,
            publish,
        );
    }
    let dimension = crate::menu_checkpoint::dimension_key(world).ok_or(ReplayError::Unavailable)?;
    settle_cells(
        world,
        &dimension,
        std::slice::from_ref(cell),
        drops,
        false,
        Some((player, checkpoint)),
        Settlement::Normal,
        publish,
    )
}

fn append_cell_edits(
    dimension: &str,
    cells: &[CellSettlement],
    edits: &mut Vec<Edit>,
    mounted: bool,
) -> Result<(), ReplayError> {
    let mut seen = HashSet::with_capacity(cells.len());
    for cell in cells {
        if !seen.insert(cell.position) {
            return Err(ReplayError::Stale);
        }
        let pos = [cell.position.0.x, cell.position.0.y, cell.position.0.z];
        let before = CellImage {
            state: cell.expected.state,
            entity: cell.expected.entity.clone(),
        };
        let dimension = dimension.to_owned();
        let target = if mounted {
            Target::MountedCell { dimension, pos }
        } else {
            Target::Cell { dimension, pos }
        };
        edits.push(Edit {
            target,
            before: Some(before.encode(pos).ok_or(ReplayError::Stale)?),
            after: Some(cell.replacement.encode(pos).ok_or(ReplayError::Stale)?),
        });
    }
    Ok(())
}

/// Commit protected or ordinary custom-cell removals and their deferred item
/// publications together. The archive may be absent before the decision.
pub fn settle_break_output(
    world: &World,
    cells: &[CellSettlement],
    archive: Option<Edit>,
    plans: &[crate::menu_checkpoint::DropPlan],
) -> Result<(), ReplayError> {
    settle_structural_output(world, cells, archive, plans, Settlement::BreakOutput)
}

/// A sibling write still needs its own existing permission; unchanged guards
/// have no implied placement/removal authority.
pub fn mining_sibling_allowed(
    world: &World,
    player: &Player,
    clicked: BlockPos,
    cell: &CellSettlement,
) -> bool {
    use pumpkin_core::block::registry::player_block_allowed;
    let pos = cell.position;
    if world.is_in_spawn_protection(player, &pos) {
        return false;
    }
    if pos != clicked
        && cell.expected.state == cell.replacement.state
        && cell.expected.entity == cell.replacement.entity
    {
        return true;
    }
    player_block_allowed(world, player, pos, cell.expected.state, false)
        && (pos == clicked
            || player_block_allowed(world, player, pos, cell.replacement.state, true))
}

#[derive(Clone, Copy)]
pub struct MiningHand<'a> {
    pub player: &'a Player,
    pub slot: u8,
    pub tool: &'a pumpkin_data::item_stack::ItemStack,
    pub clicked: BlockPos,
}

impl MiningHand<'_> {
    fn with_current<T>(
        self,
        world: &World,
        positions: &[BlockPos],
        commit: impl FnOnce() -> Option<T>,
    ) -> Result<Option<T>, ReplayError> {
        // Native permissions and loot may call foreign code; never hold an
        // inventory/border lock over those calls. Pin the original selected
        // stack, live player/world and border through the actual decision.
        let player = self.player;
        let inventory = player.inventory();
        let _selection = inventory
            .try_selection_gate()
            .ok_or(ReplayError::Unavailable)?;
        let main = inventory
            .main_inventory
            .try_read()
            .map_err(|_| ReplayError::Unavailable)?;
        let current = main.get(usize::from(self.slot)).ok_or(ReplayError::Stale)?;
        let border = world
            .worldborder
            .try_lock()
            .map_err(|_| ReplayError::Unavailable)?;
        if inventory.get_selected_slot() != self.slot
            || current.uid != self.tool.uid
            || current.item_count != self.tool.item_count
            || !current.are_items_and_components_equal(self.tool)
            || !std::ptr::eq(world, player.world().as_ref())
            || player.get_entity().is_removed()
            || !player.living_entity.is_alive()
            || !player
                .abilities
                .try_lock()
                .is_ok_and(|abilities| abilities.allow_modify_world)
            || player.gamemode.load() != pumpkin_util::GameMode::Survival
            || !player.can_interact_with_block_at(&self.clicked, 0.0)
            || positions.iter().any(|p| {
                !border.contains_block(p.0.x, p.0.z) || world.is_in_spawn_protection(player, p)
            })
        {
            return Err(ReplayError::Stale);
        }
        Ok(commit())
    }
}

pub fn settle_player_break_output(
    world: &World,
    cells: &[CellSettlement],
    archive: Option<Edit>,
    plans: &[crate::menu_checkpoint::DropPlan],
    hand: MiningHand<'_>,
) -> Result<(), ReplayError> {
    settle_structural_output(world, cells, archive, plans, Settlement::PlayerBreak(hand))
}

fn settle_structural_output(
    world: &World,
    cells: &[CellSettlement],
    archive: Option<Edit>,
    plans: &[crate::menu_checkpoint::DropPlan],
    mode: Settlement<'_>,
) -> Result<(), ReplayError> {
    let dimension = crate::menu_checkpoint::dimension_key(world).ok_or(ReplayError::Unavailable)?;
    let mut edits = archive.into_iter().collect::<Vec<_>>();
    for plan in plans {
        edits.push(crate::player_transactions::publication(plan).ok_or(ReplayError::Stale)?);
    }
    append_cell_edits(&dimension, cells, &mut edits, false)?;
    // Unchanged siblings are live read guards, not durable writes. All cells
    // are still pinned and their exact images/incarnations checked together.
    edits.retain(|edit| edit.before != edit.after);
    let changes = settle_cells(world, &dimension, cells, edits, false, None, mode, || {})?;
    for change in changes {
        change.publish(world);
    }
    Ok(())
}

impl MultiCellStorage<'_, '_> {
    fn index(&self, target: &Target) -> Result<(usize, [i32; 3]), ReplayError> {
        let (dimension, pos) = target.cell_position().ok_or(ReplayError::Unavailable)?;
        if dimension != self.dimension {
            return Err(ReplayError::Unavailable);
        }
        let [x, y, z] = pos;
        let position = BlockPos::new(x, y, z);
        let index = self
            .mounted
            .as_ref()
            .map_or_else(
                || self.cells.iter().position(|cell| cell.position == position),
                |mounted| mounted.cells.get(&position).copied(),
            )
            .ok_or(ReplayError::Unavailable)?;
        Ok((index, pos))
    }
}

impl Storage for MultiCellStorage<'_, '_> {
    fn read(&mut self, target: &Target) -> Result<Option<Vec<u8>>, ReplayError> {
        if matches!(
            target,
            Target::Player(_)
                | Target::PlayerArrival(_)
                | Target::PlayerArrivalVitals(_)
                | Target::PlayerFood(_)
                | Target::PlayerMeal(_)
                | Target::PlayerConsumption(_)
                | Target::PlayerVitals(_)
        ) {
            return super::player::PlayerStorage(&self.server.player_data_storage).read(target);
        }
        let (index, pos) = self.index(target)?;
        let snapshot = self.checkpoints[index]
            .snapshot()
            .ok_or(ReplayError::Unavailable)?;
        // The pinned preimage is checked before settlement and again by replace.
        // A newly placed entity has a different incarnation in the after-image.
        CellImage {
            state: snapshot.state,
            entity: snapshot.entity,
        }
        .encode_for(target, pos)
        .map(Some)
        .ok_or(ReplayError::Stale)
    }

    fn apply(&mut self, edit: &Edit) -> Result<(), ReplayError> {
        if matches!(
            edit.target,
            Target::Player(_)
                | Target::PlayerArrival(_)
                | Target::PlayerArrivalVitals(_)
                | Target::PlayerFood(_)
                | Target::PlayerMeal(_)
                | Target::PlayerConsumption(_)
                | Target::PlayerVitals(_)
        ) {
            return super::player::PlayerStorage(&self.server.player_data_storage).apply(edit);
        }
        let (index, pos) = self.index(&edit.target)?;
        let after = edit
            .after
            .as_deref()
            .and_then(|bytes| CellImage::decode_for(&edit.target, pos, bytes))
            .ok_or(ReplayError::Stale)?;
        let expected = &self.cells[index].expected;
        let checkpoint = &mut self.checkpoints[index];
        let fluid = if let Some(admitted) = fluid_transition(
            &edit.target,
            expected.state,
            expected.entity.as_ref(),
            &after,
        ) {
            let destination = self
                .fluid
                .as_ref()
                .filter(|destination| destination.position == self.cells[index].position)
                .ok_or(ReplayError::Unavailable)?;
            if !admitted {
                return Err(ReplayError::Stale);
            }
            Some(destination)
        } else {
            None
        };
        let already_placed = fluid.is_some()
            && checkpoint
                .snapshot()
                .is_some_and(|cell| cell.state == after.state && cell.entity == after.entity);
        if after != self.cells[index].replacement
            || (!already_placed
                && !checkpoint.replace(expected, after.state, after.entity.as_ref()))
        {
            return Err(ReplayError::Stale);
        }
        if let Some(destination) = fluid {
            seed_transition_tick(
                destination.world,
                destination.position,
                &destination.chunk,
                expected.state,
                after.state,
            );
        }
        if let Some(mounted) = &mut self.mounted {
            // The world fence retains each changed chunk until finish. A
            // whole-chunk flush after the last cell avoids a write per block.
            mounted
                .dirty
                .insert(chunk_key(self.cells[index].position), index);
            Ok(())
        } else {
            wait(self.server, checkpoint.flush()).map_err(|_| ReplayError::Unavailable)
        }
    }

    fn finish(&mut self) -> Result<(), ReplayError> {
        if let Some(mounted) = &mut self.mounted {
            for index in mounted.dirty.drain().map(|(_, index)| index) {
                wait(self.server, self.checkpoints[index].flush())
                    .map_err(|_| ReplayError::Unavailable)?;
            }
        }
        Ok(())
    }
}

/// Settle all cells in a single journal decision under one world fence.
/// Incarnations are checked live; recovery uses persistent state and full NBT.
pub fn settle_content_entities(
    world: &World,
    cells: &[ContentEntitySettlement],
) -> Result<(), ReplayError> {
    settle_content_entities_with_archive(world, cells, None)
}

/// Commit one prepared native publication with its exact owned content debit.
pub fn settle_content_entities_with_output(
    world: &World,
    cells: &[ContentEntitySettlement],
    output: Edit,
) -> Result<(), ReplayError> {
    settle_content_entities_with(world, cells, [output], None, Settlement::Normal, || {})
}

pub fn settle_content_entities_with_archive(
    world: &World,
    cells: &[ContentEntitySettlement],
    archive: Option<Edit>,
) -> Result<(), ReplayError> {
    settle_content_entities_with(world, cells, archive, None, Settlement::Normal, || {})
}

pub fn settle_content_entities_with_player(
    world: &World,
    cells: &[ContentEntitySettlement],
    archive: Option<Edit>,
    player: &Player,
    checkpoint: crate::saved_data::ExternalCheckpoint,
    publish: impl FnOnce(),
) -> Result<(), ReplayError> {
    settle_content_entities_with(
        world,
        cells,
        archive,
        Some((player, checkpoint)),
        Settlement::Normal,
        publish,
    )
}

pub fn settle_menu_result(
    world: &World,
    cells: &[ContentEntitySettlement],
    outputs: Vec<Edit>,
    player: &Player,
    checkpoint: crate::saved_data::ExternalCheckpoint,
    publish: impl FnOnce(),
) -> Result<(), ReplayError> {
    settle_content_entities_with(
        world,
        cells,
        outputs,
        Some((player, checkpoint)),
        Settlement::MenuResult,
        publish,
    )
}

/// The active managed trial already holds its player; use its external checkpoint,
/// not a second simulated click or another acquisition of the player fence.
pub fn settle_managed_menu_experience(
    world: &World,
    cells: &[ContentEntitySettlement],
    outputs: Vec<Edit>,
) -> bool {
    settle_content_entities_with(world, cells, outputs, None, Settlement::MenuResult, || {}).is_ok()
}

/// Commit a physical menu debit with an owned archive as a read witness only.
pub fn settle_menu_archive_debit(
    world: &World,
    cells: &[ContentEntitySettlement],
    archive: &crate::saved_data::ArchiveWitness<'_>,
    player: &Player,
    checkpoint: crate::saved_data::ExternalCheckpoint,
    publish: impl FnOnce(),
) -> Result<(), ReplayError> {
    settle_content_entities_with(
        world,
        cells,
        [],
        Some((player, checkpoint)),
        Settlement::MenuArchiveDebit(archive),
        publish,
    )
}

/// One paid catalogue gesture with exactly one ground output. The carried
/// form has no block participants but still needs the existing entity fence.
pub fn settle_catalogue_overflow(
    world: &World,
    cells: &[ContentEntitySettlement],
    output: Edit,
    player: &Player,
    checkpoint: crate::saved_data::ExternalCheckpoint,
    publish: impl FnOnce(),
) -> Result<(), ReplayError> {
    settle_content_entities_with(
        world,
        cells,
        [output],
        Some((player, checkpoint)),
        Settlement::CatalogueOverflow,
        publish,
    )
}

fn settle_content_entities_with(
    world: &World,
    cells: &[ContentEntitySettlement],
    outputs: impl IntoIterator<Item = Edit>,
    direct: Option<(&Player, crate::saved_data::ExternalCheckpoint)>,
    mode: Settlement<'_>,
    publish: impl FnOnce(),
) -> Result<(), ReplayError> {
    let dimension = crate::menu_checkpoint::dimension_key(world).ok_or(ReplayError::Unavailable)?;
    let mut edits = if cells.is_empty() && matches!(mode, Settlement::CatalogueOverflow) {
        Vec::new()
    } else {
        settlement_edits(&dimension, cells)?
    };
    edits.extend(outputs);
    let cells = cells
        .iter()
        .map(|cell| CellSettlement {
            position: cell.position,
            expected: cell.expected.clone(),
            replacement: CellImage {
                state: cell.expected.state,
                entity: Some(cell.replacement.clone()),
            },
        })
        .collect::<Vec<_>>();
    let changes = settle_cells(
        world, &dimension, &cells, edits, true, direct, mode, publish,
    )?;
    debug_assert!(changes.is_empty());
    Ok(())
}

/// Pin native cells and exact content participants together. The caller
/// must hold any additional native inventory lock until its journal decision
/// is retired. The supplied storage handles only the content participants;
/// the caller layers its native storage adapter over it.
pub fn with_mixed_content(
    world: &World,
    native_positions: &[BlockPos],
    cells: &[ContentEntitySettlement],
    operation: impl FnOnce(
        &Server,
        &str,
        &tokio::sync::MutexGuard<'_, ()>,
        &mut [BlockCellCheckpoint<'_>],
        Vec<Edit>,
        &mut dyn Storage,
    ) -> bool,
) -> bool {
    with_mixed_destination(
        world,
        native_positions,
        MixedDestination::Entities(cells),
        operation,
    )
}

#[derive(Clone, Copy)]
pub enum MixedDestination<'a> {
    /// The transfer changes another participant and may only read these cells.
    GuardedEntities(&'a [ContentEntitySettlement]),
    Entities(&'a [ContentEntitySettlement]),
    Placement(&'a pumpkin_core::block::registry::JournaledPlacementCell),
    /// The native placement plan has one separately owned sided item payer.
    GuardedPlacement {
        participants: &'a [ContentEntitySettlement],
        plan: &'a [pumpkin_core::block::registry::JournaledPlacementCell],
    },
    /// A native source with the adjacent machine, route witnesses and any owned banks.
    GuardedFluidSource {
        participants: &'a [ContentEntitySettlement],
        source: &'a pumpkin_core::block::registry::JournaledPlacementCell,
        schedule_fill: bool,
    },
}

impl<'a> MixedDestination<'a> {
    const fn entities_and_plan(
        self,
    ) -> (
        &'a [ContentEntitySettlement],
        &'a [pumpkin_core::block::registry::JournaledPlacementCell],
    ) {
        match self {
            Self::Entities(cells) | Self::GuardedEntities(cells) => (cells, &[]),
            Self::Placement(cell) => (&[], std::slice::from_ref(cell)),
            Self::GuardedPlacement { participants, plan } => (participants, plan),
            Self::GuardedFluidSource {
                participants,
                source,
                ..
            } => (participants, std::slice::from_ref(source)),
        }
    }
}

pub fn with_mixed_destination(
    world: &World,
    native_positions: &[BlockPos],
    destination: MixedDestination<'_>,
    operation: impl FnOnce(
        &Server,
        &str,
        &tokio::sync::MutexGuard<'_, ()>,
        &mut [BlockCellCheckpoint<'_>],
        Vec<Edit>,
        &mut dyn Storage,
    ) -> bool,
) -> bool {
    let Some(gate) = world.try_entity_checkpoint() else {
        return false;
    };
    let result = with_fenced_destination(world, &gate, native_positions, destination, operation);
    drop(gate);
    result.is_some_and(|(applied, changes)| {
        if !matches!(
            destination,
            MixedDestination::Placement(_) | MixedDestination::GuardedPlacement { .. }
        ) {
            debug_assert!(changes.is_empty());
        }
        for change in changes {
            change.publish(world);
        }
        applied
    })
}

pub fn with_fenced_content(
    world: &World,
    gate: &tokio::sync::MutexGuard<'_, ()>,
    native_positions: &[BlockPos],
    cells: &[ContentEntitySettlement],
    operation: impl FnOnce(
        &Server,
        &str,
        &tokio::sync::MutexGuard<'_, ()>,
        &mut [BlockCellCheckpoint<'_>],
        Vec<Edit>,
        &mut dyn Storage,
    ) -> bool,
) -> bool {
    with_fenced_destination(
        world,
        gate,
        native_positions,
        MixedDestination::Entities(cells),
        operation,
    )
    .is_some_and(|(applied, changes)| {
        debug_assert!(changes.is_empty());
        applied
    })
}

/// Admit one native record and the exact machine cell that pays or accepts it.
/// Neither cell is mutated or announced without the existing joint decision.
pub fn settle_jukebox_record(
    world: &World,
    position: BlockPos,
    state: BlockStateId,
    expected: &ItemStack,
    replacement: &ItemStack,
    participant: ContentEntitySettlement,
) -> bool {
    settle_native_cell_entity(world, position, participant, |checkpoint, ticks| {
        checkpoint.prepare_jukebox_record(ticks, state, expected, replacement)
    })
}

pub fn settle_campfire_input(
    world: &World,
    position: BlockPos,
    state: BlockStateId,
    ingredient: &ItemStack,
    participant: ContentEntitySettlement,
) -> bool {
    let applied = settle_native_cell_entity(world, position, participant, |checkpoint, ticks| {
        checkpoint.prepare_campfire_input(ticks, state, ingredient)
    });
    if applied
        && let Some(world) = crate::content::shared(world)
        && world.get_block_state_id_if_loaded(&position) == Some(state)
        && let Some(entity) = world.get_block_entity(&position)
    {
        world.emit_game_event(
            pumpkin_data::game_event::GameEvent::BlockChange.name(),
            position.to_centered_f64(),
        );
        world.update_block_entity(&entity);
    }
    applied
}

fn settle_native_cell_entity(
    world: &World,
    position: BlockPos,
    participant: ContentEntitySettlement,
    plan: impl FnOnce(
        &mut BlockCellCheckpoint<'_>,
        &BlockEntityTickCheckpoint<'_>,
    ) -> Option<(BlockCellSnapshot, BlockCellSnapshot)>,
) -> bool {
    use super::Transfer;
    use crate::saved_data::{self, TransferOutcome};

    let Some(ticks) = world.try_block_entity_tick_checkpoint() else {
        return false;
    };
    let Some(gate) = world.try_entity_checkpoint() else {
        return false;
    };
    let result = with_fenced_destination(
        world,
        &gate,
        &[position],
        MixedDestination::Entities(&[participant]),
        |server, dimension, _, checkpoints, mut edits, other| {
            let [checkpoint] = checkpoints else {
                return false;
            };
            let Some((before, after)) = plan(checkpoint, &ticks) else {
                return false;
            };
            let Some((mut storage, Some(record))) = LiveCellStorage::prepare(
                server,
                checkpoint,
                dimension.to_owned(),
                [position.0.x, position.0.y, position.0.z],
                before,
                after.state,
                after.entity,
                other,
            ) else {
                return false;
            };
            edits.push(record);
            let decision = Transfer {
                id: uuid::Uuid::new_v4(),
                edits,
            };
            let path = saved_data::world_save_path(world);
            match saved_data::commit_transfer(&path, &decision, &mut storage) {
                TransferOutcome::Applied => true,
                TransferOutcome::Rejected(_) => false,
                TransferOutcome::CommittedPending(_) => {
                    saved_data::fail_stop("native block-entity transfer requires recovery")
                }
            }
        },
    );
    drop(gate);
    drop(ticks);
    result.is_some_and(|(applied, changes)| {
        for change in changes {
            change.publish(world);
        }
        applied
    })
}

pub fn with_fenced_destination(
    world: &World,
    gate: &tokio::sync::MutexGuard<'_, ()>,
    native_positions: &[BlockPos],
    destination: MixedDestination<'_>,
    operation: impl FnOnce(
        &Server,
        &str,
        &tokio::sync::MutexGuard<'_, ()>,
        &mut [BlockCellCheckpoint<'_>],
        Vec<Edit>,
        &mut dyn Storage,
    ) -> bool,
) -> Option<(bool, Vec<pumpkin_core::world::BlockCellChange>)> {
    if crate::saved_data::external_checkpoint().is_some() {
        return None;
    }
    let dimension = crate::menu_checkpoint::dimension_key(world)?;
    let (entities, plan) = destination.entities_and_plan();
    let mut edits = if entities.is_empty() {
        Vec::new()
    } else {
        settlement_edits(&dimension, entities).ok()?
    };
    let server = world.server.upgrade()?;
    let mut cells = entities
        .iter()
        .map(|cell| CellSettlement {
            position: cell.position,
            expected: cell.expected.clone(),
            replacement: CellImage {
                state: cell.expected.state,
                entity: Some(cell.replacement.clone()),
            },
        })
        .collect::<Vec<_>>();
    if append_placement(&dimension, &mut cells, &mut edits, plan).is_err()
        || (edits.is_empty()
            && !matches!(destination, MixedDestination::GuardedEntities(cells) if !cells.is_empty()))
        || plan
            .iter()
            .any(|cell| native_positions.contains(&cell.position))
    {
        return None;
    }
    let fluid_position = if let MixedDestination::GuardedFluidSource {
        source,
        schedule_fill: true,
        ..
    } = destination
    {
        let tail = edits.last_mut()?;
        let Target::Cell { dimension, pos } = &tail.target else {
            return None;
        };
        tail.target = Target::FluidCell {
            dimension: dimension.clone(),
            pos: *pos,
        };
        Some(source.position)
    } else {
        None
    };
    let positions = native_positions
        .iter()
        .copied()
        .chain(cells.iter().map(|cell| cell.position))
        .collect::<Vec<_>>();
    world.with_block_checkpoints(gate, &positions, |checkpoints| {
        let (native, content) = checkpoints.split_at_mut(native_positions.len());
        for (checkpoint, cell) in content.iter().zip(&cells) {
            if checkpoint.snapshot().as_ref() != Some(&cell.expected)
                || wait(&server, checkpoint.flush()).is_err()
            {
                return false;
            }
        }
        let fluid = if let Some(position) = fluid_position {
            let Some(loaded) = world
                .level
                .loaded_chunks
                .try_get(&position.chunk_position())
                .try_unwrap()
            else {
                return false;
            };
            Some(FluidDestination {
                world,
                position,
                chunk: loaded.value().clone(),
            })
        } else {
            None
        };
        let mut storage = MultiCellStorage {
            server: &server,
            checkpoints: content,
            dimension: &dimension,
            cells: &cells,
            fluid,
            mounted: None,
        };
        operation(&server, &dimension, gate, native, edits, &mut storage)
    })
}

/// Settle a native-selected plain cell and the caller's exact source debit
/// together. The placement pipeline is responsible for validating and
/// publishing the selected native state; this function never selects a state.
pub fn settle_placement(
    world: &World,
    cells: &[ContentEntitySettlement],
    position: BlockPos,
    before: BlockStateId,
    after: BlockStateId,
) -> Result<Vec<pumpkin_core::world::BlockCellChange>, ReplayError> {
    settle_placement_plan(
        world,
        cells,
        &[pumpkin_core::block::registry::JournaledPlacementCell {
            position,
            before,
            after,
            entity: None,
        }],
    )
}

pub(super) fn valid_archive_bucket(edits: &[Edit]) -> bool {
    let [funds, cell, outputs @ ..] = edits else {
        return false;
    };
    let Target::BucketCell { pos, dimension } = &cell.target else {
        return false;
    };
    if !matches!(funds.target, Target::Archive(_))
        || funds.before.as_ref().is_none_or(Vec::is_empty)
        || funds.after.as_ref().is_none_or(Vec::is_empty)
        || funds.before == funds.after
    {
        return false;
    }
    let image = |bytes: Option<&[u8]>| {
        let image = CellImage::decode(*pos, bytes?)?;
        image.entity.is_none().then_some(image.state)
    };
    let (Some(before), Some(after)) = (image(cell.before.as_deref()), image(cell.after.as_deref()))
    else {
        return false;
    };
    if !crate::fluid_world::archive_bucket::admitted(before, after) {
        return false;
    }
    match outputs {
        [] => true,
        [output] => valid_bucket_overflow(output, dimension, before, after),
        _ => false,
    }
}

/// A compound machine receipt must carry its exact opposite half, together
/// with the original changed content source(s). This is the existing V1
/// cell/publication format, not an independent or caller-selected harvest.
pub(super) fn valid_paired_flower_sources(edits: &[Edit]) -> bool {
    edits.iter().enumerate().all(|(index, source)| {
        let Target::FluidCell { dimension, pos } = &source.target else {
            return true;
        };
        let Some(before) = source
            .before
            .as_deref()
            .and_then(|bytes| CellImage::decode_for(&source.target, *pos, bytes))
        else {
            // Reject a recognized malformed paired source, without changing
            // the existing admission for unrelated legacy cell images.
            return !source
                .before
                .as_deref()
                .and_then(crate::content::read_nbt)
                .is_some_and(|tag| {
                    matches!(
                        tag.get_compound("state")
                            .and_then(|state| state.get_string("Name")),
                        Some(
                            "minecraft:sunflower"
                                | "minecraft:lilac"
                                | "minecraft:peony"
                                | "minecraft:rose_bush"
                        )
                    )
                });
        };
        if crate::fluid_world::paired_flower_half(before.state).is_none() {
            return true;
        }
        let Some(after) = source
            .after
            .as_deref()
            .and_then(|bytes| CellImage::decode_for(&source.target, *pos, bytes))
        else {
            return false;
        };
        let Some((other, funds)) = edits[..index].split_last() else {
            return false;
        };
        let Target::Cell {
            dimension: other_dimension,
            pos: other_pos,
        } = &other.target
        else {
            return false;
        };
        if dimension != other_dimension || before.entity.is_some() || after.entity.is_some() {
            return false;
        }
        let (Some(other_before), Some(other_after)) = (
            other
                .before
                .as_deref()
                .and_then(|bytes| CellImage::decode(*other_pos, bytes)),
            other
                .after
                .as_deref()
                .and_then(|bytes| CellImage::decode(*other_pos, bytes)),
        ) else {
            return false;
        };
        if other_before.entity.is_some()
            || other_after.entity.is_some()
            || other_after.state != Block::AIR.default_state.id
            || !crate::fluid_world::paired_flower_matches(
                BlockPos::new(pos[0], pos[1], pos[2]),
                before.state,
                after.state,
                BlockPos::new(other_pos[0], other_pos[1], other_pos[2]),
                other_before.state,
            )
        {
            return false;
        }
        !funds.is_empty()
            && funds
                .iter()
                .all(|fund| changed_flower_fund(fund, dimension))
            && edits[index + 1..].iter().all(|output| {
                let Target::Publication(id) = &output.target else {
                    return false;
                };
                output.before.is_none()
                    && output
                        .after
                        .as_deref()
                        .and_then(|data| crate::menu_checkpoint::DropPlan::decode(*id, data))
                        .is_some_and(|drop| {
                            drop.dimension == dimension.as_str()
                                && drop.record.get_string("id") == Some("minecraft:item")
                        })
            })
    })
}

/// Compare the stable saved content names and the exact changed entity, not
/// a runtime registry index during startup's journal decoding. Live
/// admission has already checked that every such cell belongs to the mod.
fn changed_flower_fund(fund: &Edit, dimension: &str) -> bool {
    let Target::Cell {
        dimension: fund_dimension,
        pos,
    } = &fund.target
    else {
        return false;
    };
    if fund_dimension != dimension || fund.before == fund.after {
        return false;
    }
    let decode = |data: Option<&[u8]>| {
        let bytes = data?;
        let tag = crate::content::read_nbt(bytes)?;
        if tag.child_tags.len() != 2 || Nbt::from(tag.clone()).write_canonical().as_ref() != bytes {
            return None;
        }
        let state = tag.get_compound("state")?.clone();
        let entity = tag.get_compound("entity")?.clone();
        let name = state.get_string("Name")?;
        let (namespace, path) = name.split_once(':')?;
        if namespace.is_empty()
            || namespace == "minecraft"
            || path.is_empty()
            || entity.get_string("id")?.is_empty()
            || [
                entity.get_int("x")?,
                entity.get_int("y")?,
                entity.get_int("z")?,
            ] != *pos
            || entity.get("PumpkinCustomData").is_some()
            || entity.get("BukkitValues").is_some()
        {
            return None;
        }
        Some((state, entity))
    };
    let (Some((before, old_entity)), Some((after, new_entity))) = (
        decode(fund.before.as_deref()),
        decode(fund.after.as_deref()),
    ) else {
        return false;
    };
    before == after
        && old_entity.get_string("id") == new_entity.get_string("id")
        && old_entity != new_entity
}

fn valid_bucket_overflow(
    output: &Edit,
    dimension: &str,
    before: BlockStateId,
    after: BlockStateId,
) -> bool {
    let (Target::Publication(id), Some(item)) = (
        &output.target,
        crate::fluid_world::archive_bucket::pickup_result(before, after),
    ) else {
        return false;
    };
    output.before.is_none()
        && output
            .after
            .as_deref()
            .and_then(|data| crate::menu_checkpoint::DropPlan::decode(*id, data))
            .is_some_and(|drop| {
                drop.dimension == dimension
                    && drop.record.get_string("id") == Some("minecraft:item")
                    && drop
                        .record
                        .get_compound("Item")
                        .and_then(ItemStack::read_item_stack)
                        .is_some_and(|stack| {
                            stack.item_count == 1
                                && stack.are_items_and_components_equal(&ItemStack::new(1, item))
                        })
            })
}

#[cfg(test)]
mod paired_flower_receipt_tests {
    use super::*;
    use pumpkin_data::block_properties::{DoubleBlockHalf, TallSeagrassLikeProperties};

    fn paired_flower_funds(fund_pos: [i32; 3]) -> Edit {
        // Structural receipt test: stable content NBT must be checked before
        // runtime registrations, and does not itself grant a live owner debit.
        let fund_image = |amount: i32| {
            let mut state = NbtCompound::new();
            state.put_string("Name", "refinedstorage:64b_fluid_storage_block".to_owned());
            let mut entity = NbtCompound::new();
            entity.put_string("id", "refinedstorage:64b_fluid_storage_block".to_owned());
            entity.put_int("x", fund_pos[0]);
            entity.put_int("y", fund_pos[1]);
            entity.put_int("z", fund_pos[2]);
            entity.put_int("test_measure", amount);
            let mut image = NbtCompound::new();
            image.put_compound("state", state);
            image.put_compound("entity", entity);
            Nbt::from(image).write_canonical().to_vec()
        };
        Edit {
            target: Target::Cell {
                dimension: String::new(),
                pos: fund_pos,
            },
            before: Some(fund_image(1000)),
            after: Some(fund_image(0)),
        }
    }

    #[test]
    fn paired_flower_receipt_keeps_one_exact_other_cell_and_funds() -> Result<(), &'static str> {
        let mut properties =
            TallSeagrassLikeProperties::from_state_id(Block::SUNFLOWER.default_state.id);
        properties.half = DoubleBlockHalf::Lower;
        let lower = properties.to_state_id(&Block::SUNFLOWER);
        properties.half = DoubleBlockHalf::Upper;
        let upper = properties.to_state_id(&Block::SUNFLOWER);
        let other_pos = [9, 73, 4];
        let source_pos = [9, 72, 4];
        let plain = |pos: [i32; 3], state: BlockStateId| {
            CellImage {
                state,
                entity: None,
            }
            .encode(pos)
        };
        let source = Edit {
            target: Target::FluidCell {
                dimension: String::new(),
                pos: source_pos,
            },
            before: plain(source_pos, lower),
            after: plain(source_pos, Block::WATER.default_state.id),
        };
        let other = Edit {
            target: Target::Cell {
                dimension: String::new(),
                pos: other_pos,
            },
            before: plain(other_pos, upper),
            after: plain(other_pos, Block::AIR.default_state.id),
        };
        let funds = paired_flower_funds([7, 72, 4]);
        let id = uuid::Uuid::new_v4();
        let receipt = |edits| super::super::Transfer { id, edits };
        let data = receipt(vec![funds.clone(), other.clone(), source.clone()])
            .encode()
            .ok_or("valid paired flower structure")?;
        assert!(super::super::Transfer::decode(id, &data).is_some());
        let mut malformed =
            crate::content::read_nbt(source.before.as_deref().ok_or("paired flower preimage")?)
                .ok_or("read paired flower preimage")?;
        malformed.put_int("unexpected", 1);
        let malformed = Edit {
            before: Some(Nbt::from(malformed).write_canonical().to_vec()),
            ..source.clone()
        };
        assert!(
            receipt(vec![funds.clone(), other.clone(), malformed])
                .encode()
                .is_none()
        );
        assert!(
            receipt(vec![other.clone(), source.clone()])
                .encode()
                .is_none()
        );
        assert!(
            receipt(vec![funds.clone(), source.clone()])
                .encode()
                .is_none()
        );
        let wrong_half = Edit {
            before: plain(other_pos, lower),
            ..other.clone()
        };
        assert!(
            receipt(vec![funds.clone(), wrong_half, source.clone()])
                .encode()
                .is_none()
        );
        let wrong_dimension = Edit {
            target: Target::Cell {
                dimension: "DIM-1".into(),
                pos: other_pos,
            },
            ..other.clone()
        };
        assert!(
            receipt(vec![funds.clone(), wrong_dimension, source.clone()])
                .encode()
                .is_none()
        );
        let no_debit = Edit {
            after: funds.before.clone(),
            ..funds
        };
        assert!(receipt(vec![no_debit, other, source]).encode().is_none());
        Ok(())
    }
}

#[cfg(test)]
mod archive_bucket_receipt_tests {
    use super::*;

    #[test]
    fn persisted_bucket_rejects_orphan_malformed_and_extra_participants() -> Result<(), &'static str>
    {
        use pumpkin_data::Block;
        let pos = [2, 70, 4];
        let image = |state| {
            CellImage {
                state,
                entity: None,
            }
            .encode(pos)
        };
        let funds = Edit {
            target: Target::Archive("create:train".into()),
            before: Some(vec![1]),
            after: Some(vec![2]),
        };
        let cell = Edit {
            target: Target::BucketCell {
                // Journal keys are relative save folders; the Overworld is the root.
                dimension: String::new(),
                pos,
            },
            before: image(BlockStateId::AIR),
            after: image(Block::WATER.default_state.id),
        };
        let id = uuid::Uuid::new_v4();
        let receipt = |edits| super::super::Transfer { id, edits };
        let wrong_folder = Edit {
            target: Target::BucketCell {
                dimension: "minecraft:overworld".into(),
                pos,
            },
            ..cell.clone()
        };
        assert!(
            receipt(vec![funds.clone(), wrong_folder])
                .encode()
                .is_none()
        );
        let empty = Edit {
            before: Some(Vec::new()),
            ..funds.clone()
        };
        assert!(receipt(vec![empty, cell.clone()]).encode().is_none());
        let no_debit = Edit {
            after: funds.before.clone(),
            ..funds.clone()
        };
        assert!(receipt(vec![no_debit, cell.clone()]).encode().is_none());
        let data = receipt(vec![funds.clone(), cell.clone()])
            .encode()
            .ok_or("valid paired bucket receipt")?;
        assert!(super::super::Transfer::decode(id, &data).is_some());
        assert!(receipt(vec![cell.clone()]).encode().is_none());
        assert!(
            receipt(vec![
                funds.clone(),
                cell.clone(),
                Edit {
                    target: Target::Archive("create:other".into()),
                    ..funds.clone()
                }
            ])
            .encode()
            .is_none()
        );
        let bad = Edit {
            after: image(Block::DIAMOND_BLOCK.default_state.id),
            ..cell.clone()
        };
        assert!(receipt(vec![funds.clone(), bad]).encode().is_none());
        assert!(receipt(vec![cell, funds]).encode().is_none());
        Ok(())
    }
}

/// Settle one native bucket cell, its already funded archive and at most one
/// filled pickup overflow using the existing persisted-archive and drop path.
pub fn settle_archive_bucket(
    world: &World,
    position: BlockPos,
    before: BlockStateId,
    after: BlockStateId,
    archive: Edit,
    overflow: Option<crate::menu_checkpoint::DropPlan>,
) -> Result<Vec<pumpkin_core::world::BlockCellChange>, ReplayError> {
    if !crate::fluid_world::archive_bucket::admitted(before, after)
        || !matches!(archive.target, Target::Archive(_))
        || archive.before.as_ref().is_none_or(Vec::is_empty)
        || archive.after.as_ref().is_none_or(Vec::is_empty)
    {
        return Err(ReplayError::Stale);
    }
    let dimension = crate::menu_checkpoint::dimension_key(world).ok_or(ReplayError::Unavailable)?;
    let coordinates = [position.0.x, position.0.y, position.0.z];
    let cells = [CellSettlement {
        position,
        expected: BlockCellSnapshot {
            state: before,
            incarnation: 0,
            entity: None,
        },
        replacement: CellImage {
            state: after,
            entity: None,
        },
    }];
    let cell = Edit {
        target: Target::BucketCell {
            dimension: dimension.clone(),
            pos: coordinates,
        },
        before: Some(
            CellImage {
                state: before,
                entity: None,
            }
            .encode(coordinates)
            .ok_or(ReplayError::Stale)?,
        ),
        after: Some(
            cells[0]
                .replacement
                .encode(coordinates)
                .ok_or(ReplayError::Stale)?,
        ),
    };
    let water_fill = after == Block::WATER.default_state.id || after.is_waterlogged();
    let mut edits = vec![archive, cell];
    let publishes_return = overflow.is_some();
    if let Some(output) = overflow {
        let publication =
            crate::player_transactions::publication(&output).ok_or(ReplayError::Stale)?;
        if !valid_bucket_overflow(&publication, &dimension, before, after) {
            return Err(ReplayError::Stale);
        }
        edits.push(publication);
    }
    settle_cells(
        world,
        &dimension,
        &cells,
        edits,
        false,
        None,
        Settlement::ArchiveBucket {
            water_fill,
            publishes_return,
        },
        || {},
    )
}

/// Settle one native-selected fluid placement, any block loot and its digital
/// debits. Only the actual destination is marked for native flow on replay.
pub fn settle_fluid_source(
    world: &World,
    cells: &[ContentEntitySettlement],
    position: BlockPos,
    before: BlockStateId,
    after: BlockStateId,
    counterpart: Option<pumpkin_core::block::registry::JournaledPlacementCell>,
    drops: &[crate::menu_checkpoint::DropPlan],
) -> Result<Vec<pumpkin_core::world::BlockCellChange>, ReplayError> {
    if crate::fluid_world::paired_flower_half(before).is_some() != counterpart.is_some() {
        return Err(ReplayError::Stale);
    }
    if CampfireBlockEntity::waterlogged_state(before) == Some(after) {
        if !drops.is_empty() || cells.iter().any(|cell| cell.position == position) {
            return Err(ReplayError::Stale);
        }
        let ticks = world
            .try_block_entity_tick_checkpoint()
            .ok_or(ReplayError::Unavailable)?;
        let dimension =
            crate::menu_checkpoint::dimension_key(world).ok_or(ReplayError::Unavailable)?;
        let edits = settlement_edits(&dimension, cells)?;
        if edits.is_empty() {
            return Err(ReplayError::Stale);
        }
        let cells = content_cells(cells);
        return settle_cells(
            world,
            &dimension,
            &cells,
            edits,
            false,
            None,
            Settlement::CampfireWaterlog {
                position,
                before,
                after,
                ticks: &ticks,
            },
            || {},
        );
    }
    let source = pumpkin_core::block::registry::JournaledPlacementCell {
        position,
        before,
        after,
        entity: None,
    };
    if let Some(other) = counterpart {
        if other.after != Block::AIR.default_state.id
            || other.entity.is_some()
            || !crate::fluid_world::paired_flower_matches(
                position,
                before,
                after,
                other.position,
                other.before,
            )
        {
            return Err(ReplayError::Stale);
        }
        // The ordinary counterpart is removed in the very same decision;
        // the last, actual source cell alone receives native flow seeding.
        return settle_placement_inner(world, cells, &[other, source], Some(drops));
    }
    settle_placement_inner(world, cells, &[source], Some(drops))
}

/// Commit the complete native-selected destination plan with the source
/// participants under the same pinned-cell fence and journal decision.
pub fn settle_placement_plan(
    world: &World,
    cells: &[ContentEntitySettlement],
    plan: &[pumpkin_core::block::registry::JournaledPlacementCell],
) -> Result<Vec<pumpkin_core::world::BlockCellChange>, ReplayError> {
    settle_placement_inner(world, cells, plan, None)
}

fn content_cells(cells: &[ContentEntitySettlement]) -> Vec<CellSettlement> {
    cells
        .iter()
        .map(|cell| CellSettlement {
            position: cell.position,
            expected: cell.expected.clone(),
            replacement: CellImage {
                state: cell.expected.state,
                entity: Some(cell.replacement.clone()),
            },
        })
        .collect()
}

fn settle_placement_inner(
    world: &World,
    cells: &[ContentEntitySettlement],
    plan: &[pumpkin_core::block::registry::JournaledPlacementCell],
    fluid_drops: Option<&[crate::menu_checkpoint::DropPlan]>,
) -> Result<Vec<pumpkin_core::world::BlockCellChange>, ReplayError> {
    let dimension = crate::menu_checkpoint::dimension_key(world).ok_or(ReplayError::Unavailable)?;
    let mut edits = settlement_edits(&dimension, cells)?;
    if edits.is_empty() || !(1..=8).contains(&plan.len()) {
        return Err(ReplayError::Stale);
    }
    let mut cells = content_cells(cells);
    append_placement(&dimension, &mut cells, &mut edits, plan)?;
    if let Some(drops) = fluid_drops {
        // The last destination is the fluid entry. An earlier paired
        // flower counterpart is an ordinary, exact removal.
        let destination = edits.last_mut().ok_or(ReplayError::Stale)?;
        let (_, pos) = destination
            .target
            .cell_position()
            .ok_or(ReplayError::Stale)?;
        destination.target = Target::FluidCell {
            dimension: dimension.clone(),
            pos,
        };
        for drop in drops {
            edits.push(crate::player_transactions::publication(drop).ok_or(ReplayError::Stale)?);
        }
    }
    settle_cells(
        world,
        &dimension,
        &cells,
        edits,
        false,
        None,
        Settlement::Normal,
        || {},
    )
}

pub fn settle_placement_with_player(
    world: &World,
    plan: &[pumpkin_core::block::registry::JournaledPlacementCell],
    archive: Option<Edit>,
    player: &Player,
    checkpoint: crate::saved_data::ExternalCheckpoint,
    collision_mask: Option<u8>,
    publish: impl FnOnce(),
) -> Result<Vec<pumpkin_core::world::BlockCellChange>, ReplayError> {
    if !(1..=abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS).contains(&plan.len()) {
        return Err(ReplayError::Stale);
    }
    let dimension = crate::menu_checkpoint::dimension_key(world).ok_or(ReplayError::Unavailable)?;
    let mut edits = archive.into_iter().collect::<Vec<_>>();
    let mut cells = Vec::with_capacity(plan.len());
    append_placement(&dimension, &mut cells, &mut edits, plan)?;
    let collision = collision_mask.map(|mask| {
        plan.iter()
            .enumerate()
            .filter(|(index, _)| mask & (1 << index) != 0)
            .map(|(_, cell)| (cell.position, cell.after))
            .collect::<Vec<_>>()
    });
    let mode = collision
        .as_deref()
        .map_or(Settlement::Normal, Settlement::Placement);
    settle_cells(
        world,
        &dimension,
        &cells,
        edits,
        false,
        Some((player, checkpoint)),
        mode,
        publish,
    )
}

pub fn settle_creative_overwrite_with_player(
    world: &World,
    cell: &pumpkin_core::block::registry::JournaledPlacementCell,
    player: &Player,
    checkpoint: crate::saved_data::ExternalCheckpoint,
    publish: impl FnOnce(),
) -> Result<Vec<pumpkin_core::world::BlockCellChange>, ReplayError> {
    let dimension = crate::menu_checkpoint::dimension_key(world).ok_or(ReplayError::Unavailable)?;
    let mut edits = Vec::new();
    let mut cells = Vec::with_capacity(1);
    append_placement(&dimension, &mut cells, &mut edits, std::slice::from_ref(cell))?;
    let collision = [(cell.position, cell.after)];
    settle_cells(
        world,
        &dimension,
        &cells,
        edits,
        false,
        Some((player, checkpoint)),
        Settlement::CreativeOverwrite(&collision),
        publish,
    )
}

pub static ARCHIVED_CELL_TRANSITION: abi::ArchivedCellTransitionV1 =
    abi::ArchivedCellTransitionV1 {
        size: size_of::<abi::ArchivedCellTransitionV1>(),
        compare: compare_archived_cell,
    };

pub static ARCHIVED_CELL_TRANSITION_V2: abi::ArchivedCellTransitionV2 =
    abi::ArchivedCellTransitionV2 {
        base: abi::ArchivedCellTransitionV1 {
            size: size_of::<abi::ArchivedCellTransitionV2>(),
            compare: compare_archived_cell,
        },
        compare_states,
    };

const fn grouped_archive_transition(size: usize) -> abi::ArchivedCellTransitionV3 {
    abi::ArchivedCellTransitionV3 {
        base: abi::ArchivedCellTransitionV2 {
            base: abi::ArchivedCellTransitionV1 {
                size,
                compare: compare_archived_cell,
            },
            compare_states,
        },
        compare_cells: compare_archived_cells,
    }
}

pub static ARCHIVED_CELL_TRANSITION_V3: abi::ArchivedCellTransitionV3 =
    grouped_archive_transition(size_of::<abi::ArchivedCellTransitionV3>());

pub static ARCHIVED_CELL_TRANSITION_V4: abi::ArchivedCellTransitionV4 =
    abi::ArchivedCellTransitionV4 {
        base: grouped_archive_transition(size_of::<abi::ArchivedCellTransitionV4>()),
        compare_owned_cell,
    };

unsafe extern "C" fn compare_states(
    raw: abi::WorldRef,
    cells: *const abi::OutputCellEdit,
    count: usize,
    archive: *const abi::OutputArchiveEdit,
) -> bool {
    if cells.is_null()
        || !(1..=abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS).contains(&count)
        || crate::saved_data::external_checkpoint().is_some()
    {
        return false;
    }
    // SAFETY: the host call borrows these initialized descriptors and world. Count is bounded above.
    let (Some(world), cells, Some(archive)) = (unsafe {
        (
            crate::content::world(raw),
            std::slice::from_raw_parts(cells, count),
            archive.as_ref(),
        )
    }) else {
        return false;
    };
    let Some(edit) = crate::block_output::archive_edit(archive) else {
        return false;
    };
    let Target::Archive(key) = &edit.target else {
        return false;
    };
    let Some((owner, _)) = key.split_once(':') else {
        return false;
    };
    let Some(plan) = cells
        .iter()
        .map(|cell| {
            let before = BlockStateId::from_runtime_id(cell.state)?;
            let after = BlockStateId::from_runtime_id(cell.replacement_state)?;
            let block = pumpkin_data::Block::from_state_id(before);
            if before == after
                || cell.replacement.len != 0
                || crate::content::block_owner(block) != Some(owner)
                || block.id != pumpkin_data::Block::from_state_id(after).id
            {
                return None;
            }
            let mut change = decode_cell(cell, before, after)?;
            change
                .replacement
                .entity
                .clone_from(&change.expected.entity);
            Some(change)
        })
        .collect::<Option<Vec<_>>>()
    else {
        return false;
    };
    settle_break_output(world, &plan, Some(edit), &[]).is_ok()
}

unsafe extern "C" fn compare_archived_cell(
    raw: abi::WorldRef,
    source: *const abi::OutputCellGuard,
    position: abi::Pos,
    state: u32,
    replacement: u32,
    archive: *const abi::OutputArchiveEdit,
) -> bool {
    // SAFETY: the caller borrows world and initialized descriptors for this call.
    let (Some(world), Some(source), Some(archive)) = (
        unsafe { crate::content::world(raw) },
        unsafe { source.as_ref() },
        unsafe { archive.as_ref() },
    ) else {
        return false;
    };
    compare_plain_archive_plan(
        world,
        source,
        archive,
        [(position, state, replacement)],
        None,
    )
    .is_some()
}

unsafe extern "C" fn compare_archived_cells(
    raw: abi::WorldRef,
    source: *const abi::OutputCellGuard,
    cells: *const abi::OutputCellEdit,
    count: usize,
    archive: *const abi::OutputArchiveEdit,
) -> bool {
    if cells.is_null()
        || !(2..=abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS).contains(&count)
        || crate::saved_data::external_checkpoint().is_some()
    {
        return false;
    }
    // SAFETY: these are borrowed for the call; the initialized descriptor count is bounded.
    let (Some(world), Some(source), cells, Some(archive)) = (unsafe {
        (
            crate::content::world(raw),
            source.as_ref(),
            std::slice::from_raw_parts(cells, count),
            archive.as_ref(),
        )
    }) else {
        return false;
    };
    if cells
        .iter()
        .any(|cell| cell.incarnation != 0 || cell.expected.len != 0 || cell.replacement.len != 0)
    {
        return false;
    }
    compare_plain_archive_plan(
        world,
        source,
        archive,
        cells
            .iter()
            .map(|cell| (cell.position, cell.state, cell.replacement_state)),
        Some(raw),
    )
    .is_some()
}

fn compare_plain_archive_plan(
    world: &World,
    source: &abi::OutputCellGuard,
    archive: &abi::OutputArchiveEdit,
    rows: impl IntoIterator<Item = (abi::Pos, u32, u32)>,
    owned_tick: Option<abi::WorldRef>,
) -> Option<()> {
    let dimension = crate::menu_checkpoint::dimension_key(world)?;
    let guard = decode_guard(source)?;
    let archive = crate::block_output::archive_edit(archive)?;
    if let Some(raw) = owned_tick {
        named_archive_owner(raw, &guard, &archive)?;
    }
    let mut cells = vec![unchanged_carrier(guard)];
    let mut edits = vec![archive];
    for (position, state, replacement) in rows {
        let before = BlockStateId::from_runtime_id(state)?;
        let after = BlockStateId::from_runtime_id(replacement)?;
        let position = crate::content::block_pos(position);
        if cells.iter().any(|cell| cell.position == position)
            || before.to_state().has_block_entity()
            || after.to_state().has_block_entity()
        {
            return None;
        }
        if before == after {
            cells.push(CellSettlement {
                position,
                expected: BlockCellSnapshot {
                    state: before,
                    incarnation: 0,
                    entity: None,
                },
                replacement: CellImage {
                    state: before,
                    entity: None,
                },
            });
        } else {
            append_placement(
                &dimension,
                &mut cells,
                &mut edits,
                &[pumpkin_core::block::registry::JournaledPlacementCell {
                    position,
                    before,
                    after,
                    entity: None,
                }],
            )
            .ok()?;
        }
    }
    let changes = settle_cells(
        world,
        &dimension,
        &cells,
        edits,
        false,
        None,
        Settlement::Normal,
        || {},
    )
    .ok()?;
    for change in changes {
        change.publish(world);
    }
    Some(())
}

fn named_archive_owner<'a>(
    raw: abi::WorldRef,
    source: &ContentEntitySettlement,
    archive: &'a Edit,
) -> Option<&'a str> {
    let Target::Archive(key) = &archive.target else {
        return None;
    };
    let (owner, _) = key.split_once(':')?;
    (archive.before.is_some()
        && crate::content::block_owner(Block::from_state_id(source.expected.state)) == Some(owner)
        && crate::content::in_named_owner_tick(raw, owner))
    .then_some(owner)
}

fn unchanged_carrier(source: ContentEntitySettlement) -> CellSettlement {
    CellSettlement {
        position: source.position,
        replacement: CellImage {
            state: source.expected.state,
            entity: source.expected.entity.clone(),
        },
        expected: source.expected,
    }
}

unsafe extern "C" fn compare_owned_cell(
    raw: abi::WorldRef,
    source: *const abi::OutputCellGuard,
    cell: *const abi::OutputCellEdit,
    archive: *const abi::OutputArchiveEdit,
) -> bool {
    if crate::saved_data::external_checkpoint().is_some() {
        return false;
    }
    // SAFETY: each borrowed descriptor is initialized for this synchronous call.
    let (Some(world), Some(source), Some(cell), Some(archive)) = (unsafe {
        (
            crate::content::world(raw),
            source.as_ref(),
            cell.as_ref(),
            archive.as_ref(),
        )
    }) else {
        return false;
    };
    if cell.incarnation != 0 || cell.expected.len != 0 {
        return false;
    }
    let complete = || {
        let guard = decode_guard(source)?;
        let archive = crate::block_output::archive_edit(archive)?;
        let owner = named_archive_owner(raw, &guard, &archive)?;
        let before = BlockStateId::from_runtime_id(cell.state)?;
        let after = BlockStateId::from_runtime_id(cell.replacement_state)?;
        let position = crate::content::block_pos(cell.position);
        if before == after
            || before.to_state().has_block_entity()
            || pumpkin_data::content::state(before.as_u32())
                .is_some_and(|block| block.entity.is_some())
            || pumpkin_core::world::is_protected_cell(before)
            || crate::content::block_owner(Block::from_state_id(after)) != Some(owner)
            || !crate::lock(&world.worldborder).contains_block(cell.position.x, cell.position.z)
        {
            return None;
        }
        let entity_type = pumpkin_data::content::state(after.as_u32())?.entity?;
        let mut entity = crate::block_output::optional_entity(cell.replacement)??;
        // Identity and coordinates always come from the actual owned destination.
        entity.put_string("id", entity_type.to_owned());
        entity.put_int("x", cell.position.x);
        entity.put_int("y", cell.position.y);
        entity.put_int("z", cell.position.z);
        let dimension = crate::menu_checkpoint::dimension_key(world)?;
        let mut cells = vec![unchanged_carrier(guard)];
        let mut edits = vec![archive];
        append_placement(
            &dimension,
            &mut cells,
            &mut edits,
            &[pumpkin_core::block::registry::JournaledPlacementCell {
                position,
                before,
                after,
                entity: Some(entity),
            }],
        )
        .ok()?;
        let changes = settle_cells(
            world,
            &dimension,
            &cells,
            edits,
            false,
            None,
            Settlement::Normal,
            || {},
        )
        .ok()?;
        for change in changes {
            change.publish(world);
        }
        Some(())
    };
    complete().is_some()
}

fn append_placement(
    dimension: &str,
    cells: &mut Vec<CellSettlement>,
    edits: &mut Vec<Edit>,
    plan: &[pumpkin_core::block::registry::JournaledPlacementCell],
) -> Result<(), ReplayError> {
    for destination in plan {
        let position = destination.position;
        if destination.before == destination.after
            || cells.iter().any(|cell| cell.position == position)
        {
            return Err(ReplayError::Stale);
        }
        let coordinates = [position.0.x, position.0.y, position.0.z];
        let replacement = CellImage {
            state: destination.after,
            entity: destination.entity.clone(),
        };
        edits.push(Edit {
            target: Target::Cell {
                dimension: dimension.to_owned(),
                pos: coordinates,
            },
            before: Some(
                CellImage {
                    state: destination.before,
                    entity: None,
                }
                .encode(coordinates)
                .ok_or(ReplayError::Stale)?,
            ),
            after: Some(replacement.encode(coordinates).ok_or(ReplayError::Stale)?),
        });
        cells.push(CellSettlement {
            position,
            expected: BlockCellSnapshot {
                state: destination.before,
                incarnation: 0,
                entity: None,
            },
            replacement,
        });
    }
    Ok(())
}

#[derive(Clone, Copy)]
enum Settlement<'a> {
    Normal,
    BreakOutput,
    PlayerBreak(MiningHand<'a>),
    MenuResult,
    MenuArchiveDebit(&'a crate::saved_data::ArchiveWitness<'a>),
    CatalogueOverflow,
    ArchiveBucket {
        water_fill: bool,
        publishes_return: bool,
    },
    CampfireWaterlog {
        position: BlockPos,
        before: BlockStateId,
        after: BlockStateId,
        ticks: &'a BlockEntityTickCheckpoint<'a>,
    },
    Placement(&'a [(BlockPos, BlockStateId)]),
    CreativeOverwrite(&'a [(BlockPos, BlockStateId)]),
    MountedCargo {
        gate: &'a tokio::sync::MutexGuard<'a, ()>,
        capture: bool,
    },
    TerrainCapture(&'a tokio::sync::MutexGuard<'a, ()>),
}

fn creative_overwrite_actor_current(world: &World, player: &Player, positions: &[BlockPos]) -> bool {
    player.gamemode.load() == pumpkin_util::GameMode::Creative
        && !player.get_entity().is_removed()
        && std::ptr::eq(world, player.world().as_ref())
        && player.living_entity.is_alive()
        && player.abilities.try_lock().is_ok_and(|abilities| abilities.allow_modify_world)
        && world.get_player_by_uuid(player.gameprofile.id)
            .is_some_and(|active| std::ptr::eq(active.as_ref(), player))
        && positions.iter().all(|position| !world.is_in_spawn_protection(player, position))
}

fn with_settlement_checkpoints(
    server: &Server,
    world: &World,
    positions: &[BlockPos],
    live_player: Option<&Player>,
    mode: Settlement<'_>,
    settle: impl FnOnce(&mut [BlockCellCheckpoint<'_>]) -> Result<(), ReplayError>,
) -> Result<Vec<pumpkin_core::world::BlockCellChange>, ReplayError> {
    if let Settlement::MountedCargo { gate, capture } = mode {
        let decision = if capture {
            world.with_mounted_capture_checkpoints(gate, positions, settle)
        } else {
            world.with_block_checkpoints(gate, positions, settle)
        };
        let (result, changes) = decision.ok_or(ReplayError::Unavailable)?;
        return result.map(|()| changes);
    }
    if let Settlement::TerrainCapture(gate) = mode {
        let (result, changes) = world
            .with_block_checkpoints(gate, positions, settle)
            .ok_or(ReplayError::Unavailable)?;
        return result.map(|()| changes);
    }
    // Off-tick destruction can race the tick's shared mutation fence. Retry
    // admission only, never a loot roll, stale preimage or journal decision.
    let mut settle = Some(settle);
    let mut retries = if matches!(mode, Settlement::BreakOutput | Settlement::PlayerBreak(_)) {
        4
    } else {
        0
    };
    loop {
        if let Some(gate) = world.try_entity_checkpoint() {
            if live_player.is_some_and(|player| {
                player.get_entity().is_removed() || !std::ptr::eq(world, player.world().as_ref())
            }) {
                return Err(ReplayError::Stale);
            }
            if positions.is_empty() && matches!(mode, Settlement::CatalogueOverflow) {
                let operation = settle.take().ok_or(ReplayError::Unavailable)?;
                return operation(&mut []).map(|()| Vec::new());
            }
            let mut commit = || {
                world.with_block_checkpoints(&gate, positions, |checkpoints| {
                    let operation = settle.take().ok_or(ReplayError::Unavailable)?;
                    operation(checkpoints)
                })
            };
            let decision = if let Settlement::Placement(collision)
                | Settlement::CreativeOverwrite(collision) = mode
            {
                let player = live_player.ok_or(ReplayError::Unavailable)?;
                if !player.may_build()
                    || !player.living_entity.is_alive()
                    || (matches!(mode, Settlement::CreativeOverwrite(_))
                        && !creative_overwrite_actor_current(world, player, positions))
                {
                    return Err(ReplayError::Stale);
                }
                pumpkin_core::block::registry::BlockRegistry::with_unobstructed_placements(
                    world,
                    &gate,
                    collision,
                    || {
                        // The mask selects collision shapes only. Every cell
                        // must stay inside the border until the decision.
                        let border = world.worldborder.try_lock().ok()?;
                        if positions
                            .iter()
                            .any(|pos| !border.contains_block(pos.0.x, pos.0.z))
                        {
                            return None;
                        }
                        commit()
                    },
                )
            } else if let Settlement::PlayerBreak(hand) = mode {
                hand.with_current(world, positions, commit)?
            } else if let Settlement::ArchiveBucket { water_fill, .. } = mode {
                let border = world
                    .worldborder
                    .try_lock()
                    .map_err(|_| ReplayError::Unavailable)?;
                if positions.len() != 1
                    || !border.contains_block(positions[0].0.x, positions[0].0.z)
                    || (water_fill && world.water_evaporates(&positions[0]))
                {
                    return Err(ReplayError::Stale);
                }
                commit()
            } else {
                commit()
            };
            if let Some((result, changes)) = decision {
                return result.map(|()| changes);
            }
        }
        // The entity gate must be released before waiting for a writer.
        if retries == 0
            || positions
                .iter()
                .any(|pos| !world.is_in_build_limit(*pos) || !world.is_loaded(pos))
        {
            return Err(ReplayError::Unavailable);
        }
        retries -= 1;
        wait(server, async {
            tokio::time::sleep(std::time::Duration::from_millis(1)).await;
        });
    }
}

#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
fn settle_cells(
    world: &World,
    dimension: &str,
    cells: &[CellSettlement],
    mut edits: Vec<Edit>,
    allow_menu: bool,
    direct: Option<(&Player, crate::saved_data::ExternalCheckpoint)>,
    mode: Settlement<'_>,
    publish: impl FnOnce(),
) -> Result<Vec<pumpkin_core::world::BlockCellChange>, ReplayError> {
    use crate::saved_data::{self, TransferOutcome};

    let server = world.server.upgrade().ok_or(ReplayError::Unavailable)?;
    let path = saved_data::world_save_path(world);
    let (live_player, player, managed) = match (direct, saved_data::external_checkpoint()) {
        (None, None) => (None, None, false),
        (Some((player, checkpoint)), None)
            if checkpoint.player == player.gameprofile.id
                && checkpoint.path == path
                && server
                    .player_data_storage
                    .save_root()
                    .is_some_and(|root| root == world.level.level_folder.root_folder) =>
        {
            (Some(player), Some(checkpoint), false)
        }
        (None, Some((checkpoint, false)))
            if allow_menu
                && checkpoint.path == path
                && server
                    .player_data_storage
                    .save_root()
                    .is_some_and(|root| root == world.level.level_folder.root_folder) =>
        {
            (None, Some(checkpoint), true)
        }
        _ => return Err(ReplayError::Unavailable),
    };
    let has_player = player.is_some();
    let mut positions = cells.iter().map(|cell| cell.position).collect::<Vec<_>>();
    if let Settlement::CampfireWaterlog { position, .. } = mode {
        positions.push(position);
    }
    let result = with_settlement_checkpoints(
        &server,
        world,
        &positions,
        live_player,
        mode,
        |checkpoints| {
            let mut with_campfire;
            let cells = if let Settlement::CampfireWaterlog {
                position,
                before,
                after,
                ticks,
            } = mode
            {
                let expected = checkpoints
                    .last_mut()
                    .ok_or(ReplayError::Unavailable)?
                    .prepare_campfire_waterlogging(ticks, before, after)
                    .ok_or(ReplayError::Stale)?;
                let pos = [position.0.x, position.0.y, position.0.z];
                let target = Target::FluidCell {
                    dimension: dimension.to_owned(),
                    pos,
                };
                let before = CellImage {
                    state: before,
                    entity: expected.entity.clone(),
                };
                let replacement = CellImage {
                    state: after,
                    entity: expected.entity.clone(),
                };
                let before_bytes = before.encode_for(&target, pos).ok_or(ReplayError::Stale)?;
                let after_bytes = replacement
                    .encode_for(&target, pos)
                    .ok_or(ReplayError::Stale)?;
                edits.push(Edit {
                    target,
                    before: Some(before_bytes),
                    after: Some(after_bytes),
                });
                with_campfire = cells.to_vec();
                with_campfire.push(CellSettlement {
                    position,
                    expected,
                    replacement,
                });
                with_campfire.as_slice()
            } else {
                cells
            };
            for (checkpoint, cell) in checkpoints.iter_mut().zip(cells) {
                if matches!(mode, Settlement::MountedCargo { capture: true, .. })
                    && cell.expected.state.is_vanilla()
                    && cell.expected.entity.is_some()
                {
                    // Must be an admitted, replayable transition before the
                    // archive can acquire material ownership.
                    if cell.replacement.state != BlockStateId::AIR
                        || cell.replacement.entity.is_some()
                    {
                        return Err(ReplayError::Unavailable);
                    }
                    checkpoint
                        .prepare_mounted_inventory_capture(&cell.expected)
                        .ok_or(ReplayError::Unavailable)?;
                }
                let snapshot = checkpoint.snapshot().ok_or(ReplayError::Unavailable)?;
                if snapshot != cell.expected {
                    return Err(ReplayError::Stale);
                }
            }
            if edits.is_empty() && !has_player {
                return Ok(());
            }
            let mounted = (matches!(mode, Settlement::TerrainCapture(_))
                || (matches!(mode, Settlement::MountedCargo { .. })
                    && cells.len() > abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS))
                .then(|| MountedChunks {
                    cells: cells
                        .iter()
                        .enumerate()
                        .map(|(index, cell)| (cell.position, index))
                        .collect(),
                    dirty: HashMap::new(),
                });
            // Every exact preimage must reach disk before the single commit
            // point. All cells in the same pinned chunk share its write.
            let mut flushed = HashSet::new();
            for (checkpoint, cell) in checkpoints.iter().zip(cells) {
                if mounted.is_none() || flushed.insert(chunk_key(cell.position)) {
                    wait(&server, checkpoint.flush()).map_err(|_| ReplayError::Unavailable)?;
                }
            }
            if let Some(checkpoint) = player {
                let persisted = server
                    .player_data_storage
                    .save_menu_preimage(
                        &checkpoint.player,
                        checkpoint.before_order,
                        checkpoint.before_nbt,
                    )
                    .map_err(|_| ReplayError::Unavailable)?;
                if crate::menu_checkpoint::Image::from_nbt(checkpoint.player, &persisted)
                    .and_then(|image| image.encode())
                    .as_ref()
                    != Some(&checkpoint.before)
                {
                    return Err(ReplayError::Stale);
                }
                edits.push(player_participant(
                    checkpoint.player,
                    checkpoint.before,
                    checkpoint.after,
                ));
            }
            // The checkpoint already pins this loaded map entry; never take a
            // blocking second shard read or touch a new chunk during settlement.
            let fluid = edits
                .iter()
                .find_map(|edit| match &edit.target {
                    Target::FluidCell { pos: [x, y, z], .. }
                    | Target::BucketCell { pos: [x, y, z], .. } => Some(BlockPos::new(*x, *y, *z)),
                    _ => None,
                })
                .map(|position| {
                    let loaded = world
                        .level
                        .loaded_chunks
                        .try_get(&position.chunk_position())
                        .try_unwrap()
                        .ok_or(ReplayError::Unavailable)?;
                    Ok::<_, ReplayError>(FluidDestination {
                        world,
                        position,
                        chunk: loaded.value().clone(),
                    })
                })
                .transpose()?;
            if matches!(mode, Settlement::CreativeOverwrite(_))
                && live_player.is_none_or(|player| !creative_overwrite_actor_current(world, player, &positions))
            {
                return Err(ReplayError::Stale);
            }
            let transfer = super::Transfer {
                id: uuid::Uuid::new_v4(),
                edits,
            };
            let mut storage = MultiCellStorage {
                server: &server,
                checkpoints,
                dimension,
                cells,
                fluid,
                mounted,
            };
            let outcome = if let Settlement::MenuArchiveDebit(witness) = mode {
                saved_data::commit_archive_witness_transfer(&path, &transfer, &mut storage, witness)
            } else if matches!(
                mode,
                Settlement::BreakOutput
                    | Settlement::PlayerBreak(_)
                    | Settlement::MenuResult
                    | Settlement::CatalogueOverflow
                    | Settlement::ArchiveBucket {
                        publishes_return: true,
                        ..
                    }
            ) {
                // Like single-cell block output, an absent archive preimage
                // may be created as part of this decision. The publication
                // adapter still verifies every prospective entity UUID.
                crate::player_transactions::commit_with_publications(
                    &path,
                    &transfer,
                    world,
                    &server,
                    &mut storage,
                )
            } else if transfer
                .edits
                .iter()
                .any(|edit| matches!(edit.target, Target::Archive(_)))
            {
                saved_data::commit_persisted_archive_transfer(&path, &transfer, &mut storage)
            } else if transfer
                .edits
                .iter()
                .any(|edit| matches!(edit.target, Target::Publication(_)))
            {
                crate::player_transactions::commit_with_publications(
                    &path,
                    &transfer,
                    world,
                    &server,
                    &mut storage,
                )
            } else {
                saved_data::commit_transfer(&path, &transfer, &mut storage)
            };
            match outcome {
                TransferOutcome::Rejected(error) => Err(error),
                TransferOutcome::Applied => {
                    publish();
                    Ok(())
                }
                TransferOutcome::CommittedPending(error) => {
                    tracing::error!(?error, "multi-block settlement could not publish");
                    saved_data::fail_stop("multi-block entity settlement requires recovery")
                }
            }
        },
    );
    if managed && result.is_ok() {
        saved_data::acknowledge_external_checkpoint();
    }
    result
}

/// Startup-only storage for physical cell transitions. Never generate an
/// unknown chunk, or treat a failed disk read as air. Live publication must
/// use a separate fenced adapter; a loaded chunk is rejected here.
pub struct CellStorage<'a> {
    pub server: &'a Server,
    pub root: &'a Path,
}

impl CellStorage<'_> {
    fn chunk(
        &self,
        dimension: &str,
        pos: BlockPos,
    ) -> Result<(Arc<World>, SyncChunk), ReplayError> {
        let world = world_for(self.server, self.root, dimension)?;
        let chunk_pos = pos.chunk_position();
        if !world.is_in_build_limit(pos) {
            tracing::error!(
                "transfer recovery cell {pos:?} in {dimension} is outside the build limit"
            );
            return Err(ReplayError::Unavailable);
        }
        if world.level.is_chunk_loaded(&chunk_pos) {
            tracing::error!(
                "transfer recovery cell {pos:?} in {dimension} has already been activated"
            );
            return Err(ReplayError::Unavailable);
        }
        let chunk = wait(self.server, world.level.fetch_saved_chunk(chunk_pos))
            .map_err(|err| {
                tracing::error!(
                    "transfer recovery cannot read {chunk_pos:?} in {dimension}: {err}"
                );
                ReplayError::Unavailable
            })?
            .ok_or_else(|| {
                tracing::error!(
                    "transfer recovery cannot find saved chunk {chunk_pos:?} in {dimension}"
                );
                ReplayError::Unavailable
            })?;
        Ok((world, chunk))
    }
}

impl Storage for CellStorage<'_> {
    fn read(&mut self, target: &Target) -> Result<Option<Vec<u8>>, ReplayError> {
        let (dimension, pos) = target.cell_position().ok_or(ReplayError::Unavailable)?;
        let position = BlockPos::new(pos[0], pos[1], pos[2]);
        let (_, chunk) = self.chunk(dimension, position)?;
        CellImage::read_chunk(&chunk, position)
            .and_then(|image| image.encode_for(target, pos))
            .map(Some)
            .ok_or(ReplayError::Stale)
    }

    fn apply(&mut self, edit: &Edit) -> Result<(), ReplayError> {
        let (dimension, pos) = edit
            .target
            .cell_position()
            .ok_or(ReplayError::Unavailable)?;
        let before = edit
            .before
            .as_deref()
            .and_then(|bytes| CellImage::decode_for(&edit.target, pos, bytes))
            .ok_or(ReplayError::Stale)?;
        let after = edit
            .after
            .as_deref()
            .and_then(|bytes| CellImage::decode_for(&edit.target, pos, bytes))
            .ok_or(ReplayError::Stale)?;
        let candidate =
            fluid_transition(&edit.target, before.state, before.entity.as_ref(), &after);
        let fluid = candidate.is_some();
        if candidate == Some(false) {
            return Err(ReplayError::Stale);
        }
        let position = BlockPos::new(pos[0], pos[1], pos[2]);
        let (world, chunk) = self.chunk(dimension, position)?;
        let current = CellImage::read_chunk(&chunk, position).ok_or(ReplayError::Stale)?;
        let changes = current == before;
        if !(changes || fluid && current == after) {
            return Err(ReplayError::Stale);
        }
        let (chunk_pos, relative) = position.chunk_and_chunk_relative_position();
        if changes {
            let mut records = chunk
                .pending_block_entities
                .lock()
                .map_err(|_| ReplayError::Unavailable)?;
            chunk
                .set_block_absolute_y_if(
                    relative.x as usize,
                    relative.y,
                    relative.z as usize,
                    after.state,
                    |state| state == before.state,
                )
                .ok_or(ReplayError::Stale)?;
            if let Some(entity) = after.entity {
                records.insert(position, entity);
            } else {
                records.remove(&position);
            }
        }
        if changes && before.state != after.state {
            chunk
                .light_populated
                .store(false, std::sync::atomic::Ordering::Release);
        }
        if fluid {
            seed_transition_tick(&world, position, &chunk, before.state, after.state);
        }
        wait(
            self.server,
            world.level.write_chunk_durable(chunk_pos, chunk),
        )
        .map_err(|err| {
            tracing::error!("transfer recovery cannot persist {chunk_pos:?} in {dimension}: {err}");
            ReplayError::Unavailable
        })
    }
}
