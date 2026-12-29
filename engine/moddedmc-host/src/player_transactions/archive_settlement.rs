//! Exact player/archive settlement using the existing checkpoint and journal.
use super::{
    ArchiveExperience, BlockCellSnapshot, BlockPos, BlockStateId, Edit, EntityBase, Image,
    ItemDebit, ItemStack, LiveCellStorage, LiveEntityStorage, MenuSave, NbtCompound, Player,
    PlayerInventory, Str, Target, Transfer, TransferEdit, TransferOutcome, Uuid, World, abi,
    commit_with_publications, debit_record, entity, give_batch, level_debit, menu_checkpoint,
    pickup_delay_allowed, player_drop, prepare, same, saved_data,
};
use pumpkin_core::world::BlockCellChange;
use pumpkin_inventory::inventory::Inventory;

pub(super) struct ArchiveCell {
    pub(super) placement: bool,
    pub(super) position: BlockPos,
    pub(super) before: BlockCellSnapshot,
    pub(super) state: BlockStateId,
    pub(super) entity: Option<NbtCompound>,
}

pub(super) fn parse_archive_cell(cell: &abi::ArchiveCellEdit) -> Option<ArchiveCell> {
    if (cell.incarnation == 0) != (cell.expected.len == 0)
        || cell.expected.len > abi::MAX_BLOCK_ENTITY_BYTES
        || cell.replacement.len > abi::MAX_BLOCK_ENTITY_BYTES
        || (cell.expected.len != 0 && cell.expected.ptr.is_null())
        || (cell.replacement.len != 0 && cell.replacement.ptr.is_null())
    {
        return None;
    }
    let read = |raw: Str| {
        if raw.len == 0 {
            Some(None)
        } else {
            // SAFETY: the bounded descriptor bytes are borrowed until return.
            crate::content::read_nbt(unsafe { raw.bytes() }).map(Some)
        }
    };
    Some(ArchiveCell {
        placement: false,
        position: crate::content::block_pos(cell.position),
        before: BlockCellSnapshot {
            state: BlockStateId::from_runtime_id(cell.state)?,
            incarnation: cell.incarnation,
            entity: read(cell.expected)?,
        },
        state: BlockStateId::from_runtime_id(cell.replacement_state)?,
        entity: read(cell.replacement)?,
    })
}

pub(super) fn complete_archive(outcome: TransferOutcome) -> Option<()> {
    match outcome {
        TransferOutcome::Rejected(_) => None,
        TransferOutcome::CommittedPending(_) => {
            saved_data::fail_stop("archive item transfer requires recovery")
        }
        TransferOutcome::Applied => Some(()),
    }
}

pub(super) struct ArchiveCommit {
    pub(super) cell_change: Option<BlockCellChange>,
    pub(super) experience_notification: Option<(i32, i32)>,
}

pub struct ArchivePair {
    pub key: String,
    pub before: Option<Vec<u8>>,
    pub after: Vec<u8>,
    pub cursor: ItemStack,
    pub slot: ItemStack,
    pub outputs: [Option<ItemStack>; 2],
}

pub struct SecondaryArchiveCommit {
    /// Added equipment projections not already synchronized by the native click.
    pub delivery_equipment_slots: Vec<usize>,
}

/// The fork lends the actual, checked ordinary inventory gesture with its cursor/save locked.
/// Use the same player+archive decision and cold recovery as the other paid inventory moves.
pub fn settle_secondary_pair(
    world: &World,
    player: &Player,
    press: &mut pumpkin_core::entity::player::secondary_inventory::SecondaryInventoryPress<
        '_,
        '_,
        '_,
    >,
    pair: ArchivePair,
) -> Option<super::SecondaryArchiveCommit> {
    let cursor = Some((press.cursor.clone(), pair.cursor));
    let clicked = Edit::new(press.physical_slot, press.clicked.clone(), pair.slot);
    let (slots, publications, delivery_equipment_slots) =
        if pair.outputs.iter().any(Option::is_some) {
            let mut projected = Image::from_nbt(player.gameprofile.id, &press.save.nbt)?;
            let slot = projected.slots.get_mut(clicked.slot)?;
            if !same(slot, &clicked.expected) {
                return None;
            }
            // In the released gesture the source participants pay before ordinary add/drop.
            // A singleton payer in this physical slot can therefore free its own destination.
            *slot = clicked.replacement.clone();
            let mut publications = Vec::new();
            let mut edits = give_batch(
                &projected,
                pair.outputs.iter().flatten(),
                |output, remaining| {
                    publications.push(player_drop(
                        world,
                        player,
                        output.copy_with_count(remaining),
                    )?);
                    Some(())
                },
            )?;
            let delivery_equipment_slots = edits
                .iter()
                .map(|edit| edit.slot)
                .filter(|&slot| {
                    slot != clicked.slot && (slot < 9 || slot == PlayerInventory::OFF_HAND_SLOT)
                })
                .collect();
            if let Some(filled) = edits.iter_mut().find(|edit| edit.slot == clicked.slot) {
                filled.expected = clicked.expected;
            } else {
                edits.push(clicked);
            }
            (edits, publications, delivery_equipment_slots)
        } else {
            (vec![clicked], Vec::new(), Vec::new())
        };
    commit_archive_items(
        world,
        player,
        press.save,
        press.cursor,
        pair.key,
        pair.before,
        pair.after,
        &slots,
        None,
        None,
        press.selection,
        cursor,
        None,
        None,
        publications,
        None,
    )?;
    Some(SecondaryArchiveCommit {
        delivery_equipment_slots,
    })
}

/// The native screen already sends the full slot update. Broadcast only the separate
/// held/equipment projection, after its menu and save guards are released.
pub fn sync_delivered_equipment(player: &Player, slot: usize) {
    let raw = if slot < 9 {
        36 + slot
    } else if slot == PlayerInventory::OFF_HAND_SLOT {
        45
    } else {
        return;
    };
    let stack = player.inventory().get_stack(slot);
    player.sync_screen_slot_equipment(raw, &stack);
}

fn archive_player_transfer(
    key: String,
    expected: Option<Vec<u8>>,
    replacement: Vec<u8>,
    player: Uuid,
    before: Vec<u8>,
    after: Vec<u8>,
) -> Transfer {
    Transfer {
        id: Uuid::new_v4(),
        edits: vec![
            TransferEdit {
                target: Target::Archive(key),
                before: expected,
                after: Some(replacement),
            },
            TransferEdit {
                target: Target::Player(player),
                before: Some(before),
                after: Some(after),
            },
        ],
    }
}

fn apply_cursor_edit(
    image: &mut Image,
    live: &ItemStack,
    expected: &ItemStack,
    replacement: ItemStack,
) -> Option<()> {
    if !same(live, expected) {
        return None;
    }
    image.cursor = replacement;
    Some(())
}

pub(super) fn apply_archive_slot_edits(image: &mut Image, slots: &[Edit]) -> Option<()> {
    for edit in slots {
        if !same(image.slots.get(edit.slot)?, &edit.expected) {
            return None;
        }
    }
    for edit in slots {
        image.slots[edit.slot] = edit.replacement.clone();
    }
    Some(())
}

pub(super) fn changes_staged_hand(slots: &[Edit], contains: impl Fn(usize) -> bool) -> bool {
    slots
        .iter()
        .any(|edit| contains(edit.slot) && !same(&edit.expected, &edit.replacement))
}

#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
pub(super) fn commit_archive_items(
    world: &World,
    player: &Player,
    save: &MenuSave<'_>,
    live_cursor: &mut ItemStack,
    key: String,
    expected: Option<Vec<u8>>,
    replacement: Vec<u8>,
    slots: &[Edit],
    selected: Option<u8>,
    selected_after: Option<u8>,
    selection: &pumpkin_inventory::player::player_inventory::SelectionGuard<'_>,
    cursor: Option<(ItemStack, ItemStack)>,
    source: Option<ItemDebit<'_>>,
    cell: Option<ArchiveCell>,
    publications: Vec<TransferEdit>,
    experience_edit: Option<ArchiveExperience>,
) -> Option<ArchiveCommit> {
    let server = world.server.upgrade()?;
    let root = &world.level.level_folder.root_folder;
    if server.player_data_storage.save_root()? != root
        || player.get_entity().is_removed()
        || !std::ptr::eq(world, player.world().as_ref())
    {
        return None;
    }
    let gate = if source.is_some() || cell.is_some() || !publications.is_empty() {
        Some(world.try_entity_checkpoint()?)
    } else {
        None
    };
    let mutation = match &source {
        Some(source) => Some(source.item.get_entity().try_checkpoint_mutation()?),
        None => None,
    };
    let entity_record = if let (Some(source), Some(gate)) = (&source, &gate) {
        let base = source.item.get_entity();
        let pos = base.chunk_pos.load();
        if base.is_removed()
            || base.get_vehicle().is_some()
            || !std::ptr::eq(world, base.world.load().as_ref())
            || base.entity_uuid != source.id
            || !pickup_delay_allowed(
                i16::try_from(source.item.pickup_delay_ticks()).ok()?,
                source.allow_finite_delay,
            )
        {
            return None;
        }
        for candidate in server
            .worlds
            .load()
            .iter()
            .filter(|candidate| candidate.level.level_folder.root_folder == *root)
        {
            let (live, dormant) = candidate.entity_uuid_locations(source.id)?;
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
        menu_checkpoint::transfer::block::wait(&server, world.flush_entity_checkpoint(gate, pos))
            .ok()?;
        let record = world.checkpointed_entity_record(gate, pos, source.id)?;
        let after = debit_record(
            &record,
            source.id,
            &source.before,
            &source.after,
            source.allow_finite_delay,
        )
        .ok()?;
        Some((pos, record, after))
    } else {
        None
    };
    let mut item_guard = match &source {
        Some(source) => {
            let stack = source.item.get_item_stack().try_lock().ok()?;
            if !same(&stack, &source.before) {
                return None;
            }
            Some(stack)
        }
        None => None,
    };
    let prepared = prepare(player.inventory(), slots)?;
    let id = player.gameprofile.id;
    let mut image = Image::from_nbt(id, &save.nbt)?;
    if !prepared.matches_image(&image)
        || menu_checkpoint::metadata(&save.nbt)? != save.predecessor
        || !same(live_cursor, &image.cursor)
        || selected.is_some_and(|selected| selected != image.selected)
    {
        return None;
    }
    let before = image.encode()?;
    if let Some(slot) = selected_after {
        image.selected = slot;
    }
    apply_archive_slot_edits(&mut image, slots)?;
    if let Some((expected, replacement)) = cursor {
        apply_cursor_edit(&mut image, live_cursor, &expected, replacement)?;
    }
    image.revision = image.revision.checked_add(1)?;
    let after = image.encode()?;
    let mut nbt = save.nbt.clone();
    image.write_nbt(&mut nbt)?;
    let metadata = menu_checkpoint::metadata(&nbt)?;
    let persisted = server
        .player_data_storage
        .save_menu_preimage(&id, save.before_order, save.nbt.clone())
        .ok()?;
    if Image::from_nbt(id, &persisted)?.encode()? != before {
        return None;
    }
    let mut transfer = archive_player_transfer(key, expected, replacement, id, before, after);
    transfer.edits.extend(publications);
    let experience = if let Some(experience) = experience_edit {
        use menu_checkpoint::transfer::player::{
            combine_inventory_experience, experience_image, write_experience,
        };
        let before = experience_image(&persisted)?;
        let balance = i32::from_le_bytes(before.as_slice().try_into().ok()?);
        let after = match experience {
            ArchiveExperience::Levels(levels) => {
                level_debit(balance, persisted.get_int("XpLevel")?, levels)?
            }
            ArchiveExperience::Points {
                expected,
                replacement,
            } if expected == balance => replacement,
            ArchiveExperience::Points { .. } => return None,
        };
        write_experience(&mut nbt, after)?;
        let inventory = &mut transfer.edits[1];
        inventory.target = Target::PlayerInventoryExperience(id);
        inventory.before = Some(combine_inventory_experience(
            inventory.before.take()?,
            balance,
        ));
        inventory.after = Some(combine_inventory_experience(inventory.after.take()?, after));
        Some((balance, after))
    } else {
        None
    };
    let path = saved_data::world_save_path(world);
    let publish = || {
        player.menu_checkpoint.store(metadata);
        *live_cursor = image.cursor;
        prepared.commit(slots);
        selection.publish(image.selected);
        if let (Some(stack), Some(source)) = (item_guard.as_mut(), &source) {
            **stack = source.after.clone();
        }
        drop(item_guard);
    };
    let commit = || {
        let change = if let Some(cell) = cell {
            let gate = gate.as_ref()?;
            let pos = [cell.position.0.x, cell.position.0.y, cell.position.0.z];
            let dimension = menu_checkpoint::dimension_key(world)?;
            let settle = || {
                world.with_block_checkpoint(gate, cell.position, |checkpoint| {
                    let (mut storage, edit) = LiveCellStorage::prepare(
                        &server,
                        checkpoint,
                        dimension,
                        pos,
                        cell.before,
                        cell.state,
                        cell.entity,
                        menu_checkpoint::transfer::player::PlayerStorage(
                            &server.player_data_storage,
                        ),
                    )?;
                    if let Some(edit) = edit {
                        transfer.edits.push(edit);
                    }
                    complete_archive(commit_with_publications(
                        &path,
                        &transfer,
                        world,
                        &server,
                        &mut storage,
                    ))?;
                    publish();
                    Some(())
                })
            };
            let ((), change) = if cell.placement {
                pumpkin_core::block::registry::BlockRegistry::with_unobstructed_placement(
                    world,
                    gate,
                    cell.position,
                    cell.state,
                    settle,
                )
            } else {
                settle()
            }?;
            change
        } else if let Some(source) = &source {
            let gate = gate.as_ref()?;
            let (pos, record, after) = entity_record?;
            let dimension = menu_checkpoint::dimension_key(world)?;
            let after = match after.as_ref() {
                Some(record) => Some(entity::encode(&dimension, source.id, record)?),
                None => None,
            };
            transfer.edits.push(TransferEdit {
                target: Target::Entity(source.id),
                before: Some(entity::encode(&dimension, source.id, &record)?),
                after,
            });
            let mut storage = LiveEntityStorage {
                server: &server,
                world,
                gate,
                pos,
                id: source.id,
                dimension,
            };
            complete_archive(saved_data::commit_transfer(&path, &transfer, &mut storage))?;
            publish();
            None
        } else {
            complete_archive(commit_with_publications(
                &path,
                &transfer,
                world,
                &server,
                &mut menu_checkpoint::transfer::player::PlayerStorage(&server.player_data_storage),
            ))?;
            publish();
            None
        };
        Some(change)
    };
    let (change, experience_notification) = if let Some((before, after)) = experience {
        let (change, notification) = player.try_checkpoint_experience(before, after, commit)?;
        (change, Some(notification))
    } else {
        (commit()?, None)
    };
    drop(mutation);
    if let Some(source) = source {
        source.item.finish_transfer_pickup(
            player,
            &source.before,
            if source.after.is_empty() {
                0
            } else {
                source.after.item_count
            },
        );
    }
    Some(ArchiveCommit {
        cell_change: change,
        experience_notification,
    })
}
