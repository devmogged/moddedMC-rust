//! One journal decision across fenced worlds in a single save.
use super::{
    CellImage, CellSettlement, ContentEntitySettlement, MultiCellStorage, decode_participant,
    player_participant, settlement_edits, wait,
};
use crate::{
    menu_checkpoint::{
        self,
        transfer::{Edit, ReplayError, Storage, Target, Transfer, player::PlayerStorage},
    },
    saved_data::{self, ExternalCheckpoint, TransferOutcome},
};
use moddedmc_api::abi;
use pumpkin_core::{
    entity::{EntityBase, player::Player},
    server::Server,
    world::World,
};
use std::{collections::BTreeMap, sync::Arc};

pub static DIMENSION_CAS: abi::DimensionEntityCasV1 = abi::DimensionEntityCasV1 {
    size: size_of::<abi::DimensionEntityCasV1>(),
    compare,
};

struct Group {
    key: String,
    world: Arc<World>,
    cells: Vec<CellSettlement>,
}

pub struct Plan {
    server: Arc<Server>,
    groups: Vec<Group>,
    edits: Vec<Edit>,
}

fn resolve_world(worlds: &[Arc<World>], anchor: &World, id: &str) -> Option<(String, Arc<World>)> {
    let (namespace, path) = id.split_once(':')?;
    if namespace.is_empty()
        || path.is_empty()
        || !namespace.chars().all(crate::ns_char)
        || !path.chars().all(|c| crate::ns_char(c) || c == '/')
    {
        return None;
    }
    let mut matching = worlds
        .iter()
        .filter(|world| world.dimension.minecraft_name == id);
    let world = matching.next()?;
    if matching.next().is_some()
        || world.level.cancel_token.is_cancelled()
        || world.level.level_folder.root_folder != anchor.level.level_folder.root_folder
    {
        return None;
    }
    let key = menu_checkpoint::dimension_key(world)?;
    if worlds
        .iter()
        .filter(|other| {
            other.level.level_folder.root_folder == anchor.level.level_folder.root_folder
                && menu_checkpoint::dimension_key(other).as_deref() == Some(key.as_str())
        })
        .count()
        != 1
    {
        return None;
    }
    Some((key, world.clone()))
}

impl Plan {
    fn prepare(anchor: &World, descriptors: &[abi::DimensionEntityEdit]) -> Option<Self> {
        let server = anchor.server.upgrade()?;
        if server.stop_token.is_cancelled() || saved_data::external_checkpoint().is_some() {
            return None;
        }
        let worlds = server.worlds.load_full();
        let (key, local) = resolve_world(&worlds, anchor, &anchor.dimension.minecraft_name)?;
        if !std::ptr::eq(anchor, local.as_ref()) {
            return None;
        }
        // Include the anchor even if no edited cell is local: the player
        // lifecycle fence must remain held through durable publication.
        let mut groups: BTreeMap<String, (Arc<World>, Vec<ContentEntitySettlement>)> =
            BTreeMap::from([(key, (local, Vec::new()))]);
        for descriptor in descriptors {
            if descriptor.dimension.ptr.is_null() || descriptor.dimension.len > 512 {
                return None;
            }
            // SAFETY: descriptor bytes are borrowed for this synchronous call.
            let id = unsafe { descriptor.dimension.str() };
            let (key, world) = resolve_world(&worlds, anchor, id)?;
            let cell = decode_participant(&descriptor.cell)?;
            groups
                .entry(key)
                .or_insert_with(|| (world, Vec::new()))
                .1
                .push(cell);
        }
        let mut edits = Vec::new();
        let mut prepared = Vec::new();
        for (key, (world, mut cells)) in groups {
            // Stable cell order also makes the journal order independent of
            // caller traversal order, including equal coordinates elsewhere.
            cells.sort_by_key(|cell| (cell.position.0.x, cell.position.0.y, cell.position.0.z));
            if !cells.is_empty() {
                edits.extend(settlement_edits(&key, &cells).ok()?);
            }
            let cells = cells
                .into_iter()
                .map(|cell| CellSettlement {
                    position: cell.position,
                    replacement: CellImage {
                        state: cell.expected.state,
                        entity: Some(cell.replacement),
                    },
                    expected: cell.expected,
                })
                .collect();
            prepared.push(Group { key, world, cells });
        }
        Some(Self {
            server,
            groups: prepared,
            edits,
        })
    }

    pub fn settle(
        self,
        anchor: &World,
        player: Option<(&Player, ExternalCheckpoint)>,
        publish: impl FnOnce(),
    ) -> Result<(), ReplayError> {
        let Self {
            server,
            groups,
            mut edits,
        } = self;
        let path = saved_data::world_save_path(anchor);
        let mut fallback = PlayerStorage(&server.player_data_storage);
        with_groups(
            &server,
            &groups,
            &mut fallback,
            &mut Some(|storage: &mut dyn Storage| {
                // All worlds and their loaded cells are pinned here.
                if server.stop_token.is_cancelled()
                    || groups.iter().any(|group| {
                        group.world.level.cancel_token.is_cancelled()
                            || !server
                                .worlds
                                .load()
                                .iter()
                                .any(|world| Arc::ptr_eq(world, &group.world))
                    })
                {
                    return Err(ReplayError::Unavailable);
                }
                if let Some((player, checkpoint)) = player {
                    if player.get_entity().is_removed()
                        || !std::ptr::eq(anchor, player.world().as_ref())
                        || checkpoint.player != player.gameprofile.id
                        || checkpoint.path != path
                        || !server
                            .player_data_storage
                            .save_root()
                            .is_some_and(|root| root == anchor.level.level_folder.root_folder)
                    {
                        return Err(ReplayError::Stale);
                    }
                    let persisted = server
                        .player_data_storage
                        .save_menu_preimage(
                            &checkpoint.player,
                            checkpoint.before_order,
                            checkpoint.before_nbt,
                        )
                        .map_err(|_| ReplayError::Unavailable)?;
                    if menu_checkpoint::Image::from_nbt(checkpoint.player, &persisted)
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
                if edits.is_empty() {
                    return Ok(());
                }
                let transfer = Transfer {
                    id: uuid::Uuid::new_v4(),
                    edits,
                };
                match saved_data::commit_transfer(&path, &transfer, &mut StorageRef(storage)) {
                    TransferOutcome::Rejected(error) => Err(error),
                    TransferOutcome::Applied => {
                        publish();
                        Ok(())
                    }
                    TransferOutcome::CommittedPending(_) => {
                        saved_data::fail_stop("dimension-qualified settlement requires recovery")
                    }
                }
            }),
        )
    }
}

struct StorageRef<'a>(&'a mut dyn Storage);

impl Storage for StorageRef<'_> {
    fn read(&mut self, target: &Target) -> Result<Option<Vec<u8>>, ReplayError> {
        self.0.read(target)
    }
    fn apply(&mut self, edit: &Edit) -> Result<(), ReplayError> {
        self.0.apply(edit)
    }
}

struct Layer<'a, 'b> {
    local: MultiCellStorage<'a, 'b>,
    other: &'a mut dyn Storage,
}

impl Storage for Layer<'_, '_> {
    fn read(&mut self, target: &Target) -> Result<Option<Vec<u8>>, ReplayError> {
        if matches!(target, Target::Cell { dimension, .. } if dimension == self.local.dimension) {
            self.local.read(target)
        } else {
            self.other.read(target)
        }
    }
    fn apply(&mut self, edit: &Edit) -> Result<(), ReplayError> {
        if matches!(&edit.target, Target::Cell { dimension, .. } if dimension == self.local.dimension)
        {
            self.local.apply(edit)?;
            saved_data::crash_at("host_after_dimension_participant");
            Ok(())
        } else {
            self.other.apply(edit)
        }
    }
}

/// Nest nonblocking world fences in stable save-relative order. No commit
/// runs until every preimage is pinned, checked and flushed.
fn with_groups<F>(
    server: &Server,
    groups: &[Group],
    other: &mut dyn Storage,
    finish: &mut Option<F>,
) -> Result<(), ReplayError>
where
    F: FnOnce(&mut dyn Storage) -> Result<(), ReplayError>,
{
    let Some((group, rest)) = groups.split_first() else {
        return finish.take().ok_or(ReplayError::Stale)?(other);
    };
    let gate = group
        .world
        .try_entity_checkpoint()
        .ok_or(ReplayError::Unavailable)?;
    if group.cells.is_empty() {
        return with_groups(server, rest, other, finish);
    }
    let positions = group
        .cells
        .iter()
        .map(|cell| cell.position)
        .collect::<Vec<_>>();
    let (result, changes) = group
        .world
        .with_block_checkpoints(&gate, &positions, |checkpoints| {
            for (checkpoint, cell) in checkpoints.iter().zip(&group.cells) {
                if checkpoint.snapshot().as_ref() != Some(&cell.expected) {
                    return Err(ReplayError::Stale);
                }
                wait(server, checkpoint.flush()).map_err(|_| ReplayError::Unavailable)?;
            }
            let local = MultiCellStorage {
                server,
                checkpoints,
                dimension: &group.key,
                cells: &group.cells,
            };
            with_groups(server, rest, &mut Layer { local, other }, finish)
        })
        .ok_or(ReplayError::Unavailable)?;
    debug_assert!(changes.is_empty());
    result
}

unsafe extern "C" fn compare(
    raw: abi::WorldRef,
    player: abi::EntityRef,
    slots: *const abi::PlayerSlotEdit,
    slot_count: usize,
    cells: *const abi::DimensionEntityEdit,
    cell_count: usize,
) -> bool {
    if !(1..=abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS).contains(&cell_count)
        || cells.is_null()
        || (player.is_null() && slot_count != 0)
        || (!player.is_null() && (!(1..=41).contains(&slot_count) || slots.is_null()))
    {
        return false;
    }
    // SAFETY: the anchor and bounded descriptors are borrowed for this call.
    let Some(anchor) = (unsafe { crate::content::world(raw) }) else {
        return false;
    };
    // SAFETY: the caller borrows cell_count initialized descriptors.
    let Some(plan) = Plan::prepare(anchor, unsafe {
        std::slice::from_raw_parts(cells, cell_count)
    }) else {
        return false;
    };
    if player.is_null() {
        plan.settle(anchor, None, || {}).is_ok()
    } else {
        // SAFETY: the validated player handle and bounded slots are borrowed.
        unsafe {
            crate::player_transactions::compare_dimension_cells(
                anchor, player, slots, slot_count, plan,
            )
        }
    }
}
