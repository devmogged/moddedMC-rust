//! Stable block identity and complete, canonical block-entity NBT images.

use moddedmc_api::abi;
use pumpkin_core::{
    entity::{EntityBase, player::Player},
    server::Server,
    world::{BlockCellCheckpoint, BlockCellSnapshot, World},
};
use pumpkin_data::BlockStateId;
use pumpkin_nbt::{Nbt, compound::NbtCompound};
use pumpkin_util::math::position::BlockPos;
use pumpkin_world::{block::BlockStateCodec, level::SyncChunk};
use std::{future::Future, path::Path, sync::Arc};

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
        let expected_entity =
            pumpkin_data::content::state(self.state.as_u32()).and_then(|entry| entry.entity);
        match &self.entity {
            Some(entity) => {
                if !(expected_entity.is_some() && entity.get_string("id") == expected_entity
                    || pumpkin_core::block::entities::valid_journaled_vanilla_entity(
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
        let tag = crate::content::read_nbt(bytes)?;
        let state = BlockStateCodec::state_from_nbt(tag.get_compound("state")?)?;
        let image = Self {
            state,
            entity: tag.get_compound("entity").cloned(),
        };
        (image.encode(pos)?.as_slice() == bytes).then_some(image)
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
pub struct ContentEntitySettlement {
    pub position: BlockPos,
    pub expected: BlockCellSnapshot,
    pub replacement: NbtCompound,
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
}

/// Exact persistent cell transition. The content-entity API maps its
/// participants to this internal representation without changing their state.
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
    use pumpkin_core::block::registry::player_block_allowed;
    let before = BlockStateId::from_runtime_id(edit.state)?;
    let after = BlockStateId::from_runtime_id(edit.replacement_state)?;
    let cell = decode_cell(edit, before, after)?;
    if pumpkin_core::world::is_protected_cell(before)
        || pumpkin_core::world::is_protected_cell(after)
        || world.is_in_spawn_protection(player, &cell.position)
        || !crate::lock(&world.worldborder).contains_block(edit.position.x, edit.position.z)
        || (before == after && cell.expected.entity == cell.replacement.entity)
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

pub fn decode_removal(edit: &abi::OutputCellEdit) -> Option<CellSettlement> {
    let before = BlockStateId::from_runtime_id(edit.state)?;
    let after = BlockStateId::from_runtime_id(edit.replacement_state)?;
    let fluid = if before.is_waterlogged() {
        pumpkin_data::Block::WATER.default_state.id
    } else {
        BlockStateId::AIR
    };
    if before.is_vanilla()
        || pumpkin_core::world::is_protected_cell(before)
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
    for (index, cell) in cells.iter().enumerate() {
        if cells[..index]
            .iter()
            .any(|other| other.position == cell.position)
        {
            return Err(ReplayError::Stale);
        }
        let pos = [cell.position.0.x, cell.position.0.y, cell.position.0.z];
        let before = CellImage {
            state: cell.expected.state,
            entity: cell.expected.entity.clone(),
        };
        edits.push(Edit {
            target: Target::Cell {
                dimension: dimension.clone(),
                pos,
            },
            before: Some(before.encode(pos).ok_or(ReplayError::Stale)?),
            after: Some(cell.replacement.encode(pos).ok_or(ReplayError::Stale)?),
        });
    }
    settle_cells(
        world,
        &dimension,
        cells,
        edits,
        false,
        Some((player, checkpoint)),
        publish,
    )
}

impl MultiCellStorage<'_, '_> {
    fn index(&self, target: &Target) -> Result<(usize, [i32; 3]), ReplayError> {
        let Target::Cell { dimension, pos } = target else {
            return Err(ReplayError::Unavailable);
        };
        if dimension != self.dimension {
            return Err(ReplayError::Unavailable);
        }
        let index = self
            .cells
            .iter()
            .position(|cell| [cell.position.0.x, cell.position.0.y, cell.position.0.z] == *pos)
            .ok_or(ReplayError::Unavailable)?;
        Ok((index, *pos))
    }
}

impl Storage for MultiCellStorage<'_, '_> {
    fn read(&mut self, target: &Target) -> Result<Option<Vec<u8>>, ReplayError> {
        if matches!(
            target,
            Target::Player(_)
                | Target::PlayerArrival(_)
                | Target::PlayerArrivalVitals(_)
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
        .encode(pos)
        .map(Some)
        .ok_or(ReplayError::Stale)
    }

    fn apply(&mut self, edit: &Edit) -> Result<(), ReplayError> {
        if matches!(
            edit.target,
            Target::Player(_)
                | Target::PlayerArrival(_)
                | Target::PlayerArrivalVitals(_)
                | Target::PlayerConsumption(_)
                | Target::PlayerVitals(_)
        ) {
            return super::player::PlayerStorage(&self.server.player_data_storage).apply(edit);
        }
        let (index, pos) = self.index(&edit.target)?;
        let after = edit
            .after
            .as_deref()
            .and_then(|bytes| CellImage::decode(pos, bytes))
            .ok_or(ReplayError::Stale)?;
        let expected = &self.cells[index].expected;
        let checkpoint = &mut self.checkpoints[index];
        if after != self.cells[index].replacement
            || !checkpoint.replace(expected, after.state, after.entity.as_ref())
        {
            return Err(ReplayError::Stale);
        }
        wait(self.server, checkpoint.flush()).map_err(|_| ReplayError::Unavailable)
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

fn settle_content_entities_with_archive(
    world: &World,
    cells: &[ContentEntitySettlement],
    archive: Option<Edit>,
) -> Result<(), ReplayError> {
    settle_content_entities_with(world, cells, archive, None, || {})
}

pub fn settle_content_entities_with_player(
    world: &World,
    cells: &[ContentEntitySettlement],
    archive: Option<Edit>,
    player: &Player,
    checkpoint: crate::saved_data::ExternalCheckpoint,
    publish: impl FnOnce(),
) -> Result<(), ReplayError> {
    settle_content_entities_with(world, cells, archive, Some((player, checkpoint)), publish)
}

fn settle_content_entities_with(
    world: &World,
    cells: &[ContentEntitySettlement],
    archive: Option<Edit>,
    direct: Option<(&Player, crate::saved_data::ExternalCheckpoint)>,
    publish: impl FnOnce(),
) -> Result<(), ReplayError> {
    let dimension = crate::menu_checkpoint::dimension_key(world).ok_or(ReplayError::Unavailable)?;
    let mut edits = settlement_edits(&dimension, cells)?;
    edits.extend(archive);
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
    let changes = settle_cells(world, &dimension, &cells, edits, true, direct, publish)?;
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
    Entities(&'a [ContentEntitySettlement]),
    Placement(&'a pumpkin_core::block::registry::JournaledPlacementCell),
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
    let result = with_fenced_destination(
        world,
        &gate,
        native_positions,
        destination,
        false,
        operation,
    );
    drop(gate);
    result.is_some_and(|(applied, changes)| {
        if matches!(destination, MixedDestination::Entities(_)) {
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
        false,
        operation,
    )
    .is_some_and(|(applied, changes)| {
        debug_assert!(changes.is_empty());
        applied
    })
}

/// Pin exact cell images while the caller settles a ground-item debit. The
/// debit and archive supply the durable edits even if every cell is a guard.
pub fn with_fenced_ground_content(
    world: &World,
    gate: &tokio::sync::MutexGuard<'_, ()>,
    cells: &[ContentEntitySettlement],
    operation: impl FnOnce(Vec<Edit>, &mut dyn Storage) -> bool,
) -> bool {
    with_fenced_destination(
        world,
        gate,
        &[],
        MixedDestination::Entities(cells),
        true,
        |_, _, _, _, edits, storage| operation(edits, storage),
    )
    .is_some_and(|(applied, changes)| {
        debug_assert!(changes.is_empty());
        applied
    })
}

fn with_fenced_destination(
    world: &World,
    gate: &tokio::sync::MutexGuard<'_, ()>,
    native_positions: &[BlockPos],
    destination: MixedDestination<'_>,
    allow_guard_only: bool,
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
    let (entities, plan) = match destination {
        MixedDestination::Entities(cells) => (cells, &[][..]),
        MixedDestination::Placement(cell) => (&[][..], std::slice::from_ref(cell)),
    };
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
        || (edits.is_empty() && (!allow_guard_only || entities.is_empty()))
        || plan
            .iter()
            .any(|cell| native_positions.contains(&cell.position))
    {
        return None;
    }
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
        let mut storage = MultiCellStorage {
            server: &server,
            checkpoints: content,
            dimension: &dimension,
            cells: &cells,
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

/// Commit the complete native-selected destination plan with the source
/// participants under the same pinned-cell fence and journal decision.
pub fn settle_placement_plan(
    world: &World,
    cells: &[ContentEntitySettlement],
    plan: &[pumpkin_core::block::registry::JournaledPlacementCell],
) -> Result<Vec<pumpkin_core::world::BlockCellChange>, ReplayError> {
    let dimension = crate::menu_checkpoint::dimension_key(world).ok_or(ReplayError::Unavailable)?;
    let mut edits = settlement_edits(&dimension, cells)?;
    if edits.is_empty() || !(1..=8).contains(&plan.len()) {
        return Err(ReplayError::Stale);
    }
    let mut cells = cells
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
    append_placement(&dimension, &mut cells, &mut edits, plan)?;
    settle_cells(world, &dimension, &cells, edits, false, None, || {})
}

pub fn settle_placement_with_player(
    world: &World,
    plan: &[pumpkin_core::block::registry::JournaledPlacementCell],
    archive: Option<Edit>,
    player: &Player,
    checkpoint: crate::saved_data::ExternalCheckpoint,
    publish: impl FnOnce(),
) -> Result<Vec<pumpkin_core::world::BlockCellChange>, ReplayError> {
    if !(1..=abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS).contains(&plan.len()) {
        return Err(ReplayError::Stale);
    }
    let dimension = crate::menu_checkpoint::dimension_key(world).ok_or(ReplayError::Unavailable)?;
    let mut edits = archive.into_iter().collect::<Vec<_>>();
    let mut cells = Vec::with_capacity(plan.len());
    append_placement(&dimension, &mut cells, &mut edits, plan)?;
    settle_cells(
        world,
        &dimension,
        &cells,
        edits,
        false,
        Some((player, checkpoint)),
        publish,
    )
}

pub static ARCHIVED_CELL_TRANSITION: abi::ArchivedCellTransitionV1 =
    abi::ArchivedCellTransitionV1 {
        size: size_of::<abi::ArchivedCellTransitionV1>(),
        compare: compare_archived_cell,
    };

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
    let result = || {
        let dimension = crate::menu_checkpoint::dimension_key(world)?;
        let guard = decode_participant(&abi::ContentEntityEdit {
            position: source.position,
            state: source.state,
            incarnation: source.incarnation,
            expected: source.expected,
            replacement: source.expected,
        })?;
        let archive = crate::block_output::archive_edit(archive)?;
        let before = BlockStateId::from_runtime_id(state)?;
        let after = BlockStateId::from_runtime_id(replacement)?;
        let position = crate::content::block_pos(position);
        if guard.position == position
            || before.to_state().has_block_entity()
            || after.to_state().has_block_entity()
        {
            return None;
        }
        let mut cells = vec![CellSettlement {
            position: guard.position,
            replacement: CellImage {
                state: guard.expected.state,
                entity: guard.expected.entity.clone(),
            },
            expected: guard.expected,
        }];
        let mut edits = vec![archive];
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
        let changes = settle_cells(world, &dimension, &cells, edits, false, None, || {}).ok()?;
        for change in changes {
            change.publish(world);
        }
        Some(())
    };
    result().is_some()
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

#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
fn settle_cells(
    world: &World,
    dimension: &str,
    cells: &[CellSettlement],
    mut edits: Vec<Edit>,
    allow_menu: bool,
    direct: Option<(&Player, crate::saved_data::ExternalCheckpoint)>,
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
    let positions = cells.iter().map(|cell| cell.position).collect::<Vec<_>>();
    let gate = world
        .try_entity_checkpoint()
        .ok_or(ReplayError::Unavailable)?;
    if live_player.is_some_and(|player| {
        player.get_entity().is_removed() || !std::ptr::eq(world, player.world().as_ref())
    }) {
        return Err(ReplayError::Stale);
    }
    let (result, changes) = world
        .with_block_checkpoints(&gate, &positions, |checkpoints| {
            for (checkpoint, cell) in checkpoints.iter().zip(cells) {
                let snapshot = checkpoint.snapshot().ok_or(ReplayError::Unavailable)?;
                if snapshot != cell.expected {
                    return Err(ReplayError::Stale);
                }
            }
            if edits.is_empty() && !has_player {
                return Ok(());
            }
            // Every exact preimage must reach disk before the single commit point.
            for checkpoint in checkpoints.iter() {
                wait(&server, checkpoint.flush()).map_err(|_| ReplayError::Unavailable)?;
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
            let transfer = super::Transfer {
                id: uuid::Uuid::new_v4(),
                edits,
            };
            let mut storage = MultiCellStorage {
                server: &server,
                checkpoints,
                dimension,
                cells,
            };
            let outcome = if transfer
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
        })
        .ok_or(ReplayError::Unavailable)?;
    drop(gate);
    if managed && result.is_ok() {
        saved_data::acknowledge_external_checkpoint();
    }
    result.map(|()| changes)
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
        let Target::Cell { dimension, pos } = target else {
            return Err(ReplayError::Unavailable);
        };
        let position = BlockPos::new(pos[0], pos[1], pos[2]);
        let (_, chunk) = self.chunk(dimension, position)?;
        CellImage::read_chunk(&chunk, position)
            .and_then(|image| image.encode(*pos))
            .map(Some)
            .ok_or(ReplayError::Stale)
    }

    fn apply(&mut self, edit: &Edit) -> Result<(), ReplayError> {
        let Target::Cell { dimension, pos } = &edit.target else {
            return Err(ReplayError::Unavailable);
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
        let position = BlockPos::new(pos[0], pos[1], pos[2]);
        let (world, chunk) = self.chunk(dimension, position)?;
        if CellImage::read_chunk(&chunk, position).as_ref() != Some(&before) {
            return Err(ReplayError::Stale);
        }
        let (chunk_pos, relative) = position.chunk_and_chunk_relative_position();
        {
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
        if before.state != after.state {
            chunk
                .light_populated
                .store(false, std::sync::atomic::Ordering::Release);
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

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod ground_guard_tests {
    use super::*;

    async fn ground_cell_guards(world: &World, cells: &[ContentEntitySettlement]) {
        let mut guards: Vec<_> = cells
            .iter()
            .map(|cell| {
                let (state, incarnation, tag) =
                    world.content_entity_snapshot(&cell.position).unwrap();
                ContentEntitySettlement {
                    position: cell.position,
                    expected: BlockCellSnapshot {
                        state,
                        incarnation,
                        entity: Some(tag.clone()),
                    },
                    replacement: tag,
                }
            })
            .collect();
        let ready = tokio::time::timeout(std::time::Duration::from_secs(5), async {
            loop {
                if let Some(gate) = world.try_entity_checkpoint()
                    && with_fenced_ground_content(world, &gate, &guards, |edits, _| {
                        assert!(edits.is_empty());
                        true
                    })
                {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        })
        .await;
        assert!(ready.is_ok());
        // Only the second cell is stale. Even a changed first cell cannot
        // authorize the ground/opaque archive debit through a stale guard.
        guards[0].replacement.put_int("count", 99);
        guards[1].expected.incarnation = guards[1].expected.incarnation.wrapping_add(1);
        let gate = world.try_entity_checkpoint().unwrap();
        let mut called = false;
        assert!(!with_fenced_ground_content(
            world,
            &gate,
            &guards,
            |_, _| {
                called = true;
                true
            }
        ));
        assert!(!called);
        drop(gate);
        for guard in &guards {
            assert_eq!(
                world.content_entity_snapshot(&guard.position).unwrap().2,
                *guard.expected.entity.as_ref().unwrap()
            );
        }
    }

    #[test]
    fn ground_cell_guards_reject_stale_second_cell() -> std::io::Result<()> {
        let result = std::process::Command::new(std::env::current_exe()?)
            .args([
                "--ignored",
                "--exact",
                "menu_checkpoint::transfer::block::ground_guard_tests::ground_guard_child",
                "--nocapture",
            ])
            .output()?;
        assert!(result.status.success(), "{result:?}");
        assert!(String::from_utf8_lossy(&result.stdout).contains("1 passed"));
        Ok(())
    }

    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "isolated content registry for ground guard regression"]
    #[allow(clippy::too_many_lines)]
    async fn ground_guard_child() -> Result<(), Box<dyn std::error::Error>> {
        use pumpkin_config::{AdvancedConfiguration, BasicConfiguration, TelemetryConfig};
        use pumpkin_core::{block::entities::content::ContentBlockEntity, data::VanillaData};
        use pumpkin_data::{
            Block,
            content::{BlockDefinition, Registry, StateDefinition},
            item::Item,
        };
        use pumpkin_util::math::vector2::Vector2;
        use pumpkin_world::chunk::ChunkData;

        let root = std::env::temp_dir().join(format!("mmc-multi-cell-{}", uuid::Uuid::new_v4()));
        let definition = BlockDefinition {
            name: "test:settlement_cell".into(),
            display_name: "Settlement cell".into(),
            entity: Some("test:settlement_cell".into()),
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
                predicates: pumpkin_data::content::StatePredicates::default(),
                shape: vec![],
            }],
        };
        let registry = Registry::open(&root.join("registry.dat"), &[definition], &[])?;
        let state = registry
            .block("test:settlement_cell")
            .unwrap()
            .default_state
            .id;
        registry.install()?;
        let server = Server::new(
            BasicConfiguration {
                default_level_name: root.join("world").to_string_lossy().into_owned(),
                allow_nether: false,
                allow_end: false,
                ..BasicConfiguration::default()
            },
            AdvancedConfiguration::default(),
            TelemetryConfig::default(),
            VanillaData::default(),
            vec![],
        )
        .await?;
        let world = server.worlds.load().first().cloned().unwrap();
        let chunk = ChunkData::empty_sync(0, 0);
        let mut cells = Vec::new();
        for (x, before, after) in [(1, 9, 3), (2, 2, 4), (3, 1, 5)] {
            let position = BlockPos::new(x, 64, 2);
            chunk.set_block_absolute_y(x as usize, 64, 2, state);
            let mut tag = NbtCompound::new();
            tag.put_string("id", "test:settlement_cell".into());
            tag.put_int("x", x);
            tag.put_int("y", 64);
            tag.put_int("z", 2);
            tag.put_int("count", before);
            tag.put_string("component", "preserved".into());
            let entity = Arc::new(ContentBlockEntity::from_saved(
                "test:settlement_cell",
                &tag,
                position,
            ));
            let incarnation = entity.incarnation();
            world
                .block_entities
                .entry(Vector2::new(0, 0))
                .or_default()
                .insert(position, entity);
            chunk
                .pending_block_entities
                .lock()
                .unwrap()
                .insert(position, tag.clone());
            let mut replacement = tag.clone();
            replacement.put_int("count", after);
            cells.push(ContentEntitySettlement {
                position,
                expected: BlockCellSnapshot {
                    state,
                    incarnation,
                    entity: Some(tag),
                },
                replacement,
            });
        }
        world.level.loaded_chunks.insert(Vector2::new(0, 0), chunk);
        ground_cell_guards(&world, &cells).await;
        server.shutdown().await;
        drop(world);
        drop(server);
        std::fs::remove_dir_all(root)?;
        Ok(())
    }
}
