//! Existing actor checkpoint and durable publication settlement.
use super::{
    ActorBlockEdit, DataEdit, Edit, Entity, EntityBase, ExternalCheckpoint, Image, LiveCellStorage,
    LiveEntityStorage, MenuSave, NbtTag, PayloadKind, Player, PublicationStorage, ReplayError,
    Storage, Target, Transfer, TransferEdit, TransferOutcome, Uuid, World, actor_entity_edit,
    actor_matches, actor_record_after, commit_actor, commit_actor_decision,
    direct_player_checkpoint, entity, menu_checkpoint, mounted_hand, mounted_record_after,
    prepare_actor, saved_data,
};

fn serialized_passengers(root: &Entity) -> Option<Vec<(Uuid, std::sync::Arc<dyn EntityBase>)>> {
    let children = |actor: &Entity| {
        crate::lock(actor.passengers())
            .iter()
            .filter(|rider| rider.get_player().is_none() && !rider.get_entity().is_removed())
            .cloned()
            .collect::<Vec<_>>()
    };
    let mut pending: Vec<_> = children(root)
        .into_iter()
        .map(|rider| (root.entity_uuid, rider))
        .collect();
    let mut serialized: Vec<(_, std::sync::Arc<dyn EntityBase>)> = Vec::new();
    while let Some((parent, rider)) = pending.pop() {
        let base = rider.get_entity();
        if serialized.len() >= 64
            || base.entity_uuid == root.entity_uuid
            || serialized
                .iter()
                .any(|(_, prior)| prior.get_entity().entity_uuid == base.entity_uuid)
        {
            return None;
        }
        pending.extend(
            children(base)
                .into_iter()
                .map(|child| (base.entity_uuid, child)),
        );
        serialized.push((parent, rider));
    }
    serialized.sort_unstable_by_key(|(_, rider)| rider.get_entity().entity_uuid);
    Some(serialized)
}

struct MobReplacementStorage<'a, 'g> {
    primary: LiveEntityStorage<'a, 'g>,
    secondary: Option<LiveEntityStorage<'a, 'g>>,
}

impl Storage for MobReplacementStorage<'_, '_> {
    fn read(&mut self, target: &Target) -> Result<Option<Vec<u8>>, ReplayError> {
        match self.secondary.as_mut() {
            Some(secondary) if *target == Target::Entity(secondary.id) => secondary.read(target),
            _ => self.primary.read(target),
        }
    }

    fn apply(&mut self, edit: &TransferEdit) -> Result<(), ReplayError> {
        match self.secondary.as_mut() {
            Some(secondary) if edit.target == Target::Entity(secondary.id) => secondary.apply(edit),
            _ => self.primary.apply(edit),
        }
    }
}

#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
pub(super) fn durable_actor_compare(
    world: &World,
    actor: &Entity,
    kind: PayloadKind<'_>,
    player: Option<&Player>,
    slots: &[Edit],
    payload: Option<(NbtTag, NbtTag)>,
    edits: Vec<DataEdit>,
    save: Option<&MenuSave<'_>>,
    external: Option<ExternalCheckpoint>,
    block: Option<ActorBlockEdit>,
    publications: Vec<TransferEdit>,
) -> Option<()> {
    let server = world.server.upgrade()?;
    let gate = world.try_entity_checkpoint()?;
    let owner = match kind {
        PayloadKind::MountedHand(witness) => witness.root(),
        _ => actor,
    };
    let _mutation = owner.try_checkpoint_mutation()?;
    if owner.is_removed()
        || !std::ptr::eq(world, owner.world.load().as_ref())
        || owner.get_vehicle().is_some()
        || matches!(kind, PayloadKind::ManagedMob(guard) | PayloadKind::ReplaceVillager(guard, ..)
            if !guard.matches(actor))
    {
        return None;
    }
    let riders = serialized_passengers(owner)?;
    let _rider_mutations = riders
        .iter()
        .map(|(_, rider)| rider.get_entity().try_checkpoint_mutation())
        .collect::<Option<Vec<_>>>()?;
    let current_riders = serialized_passengers(owner)?;
    if riders.len() != current_riders.len()
        || !riders.iter().zip(&current_riders).all(
            |((parent, rider), (current_parent, current))| {
                parent == current_parent && std::sync::Arc::ptr_eq(rider, current)
            },
        )
    {
        return None;
    }
    if let PayloadKind::MountedHand(witness) = kind
        && !witness.unchanged(world)
    {
        return None;
    }
    let id = owner.entity_uuid;
    let pos = owner.chunk_pos.load();
    let rider = if let Some((edit, rider_kind)) = kind.rider() {
        let rider = edit.rider;
        if !riders
            .iter()
            .any(|(parent, passenger)| *parent == id && std::ptr::eq(passenger.get_entity(), rider))
            || !actor.is_alive()
            || !rider.is_alive()
            || rider.is_removed()
            || rider.has_passengers()
            || !std::ptr::eq(world, rider.world.load().as_ref())
            || !actor.has_passenger(rider.entity_id)
            || !rider
                .get_vehicle()
                .is_some_and(|vehicle| std::ptr::eq(actor, vehicle.get_entity()))
        {
            return None;
        }
        Some((edit, rider_kind))
    } else {
        None
    };
    let root = &world.level.level_folder.root_folder;
    for candidate in server
        .worlds
        .load()
        .iter()
        .filter(|candidate| candidate.level.level_folder.root_folder == *root)
    {
        let unique = |entity: &Entity| -> Option<()> {
            let (live, dormant) = candidate.entity_uuid_locations(entity.entity_uuid)?;
            (dormant.is_empty()
                && if std::ptr::eq(world, candidate.as_ref()) {
                    live.as_slice() == [entity.chunk_pos.load()]
                } else {
                    live.is_empty()
                })
            .then_some(())
        };
        unique(owner)?;
        if matches!(kind, PayloadKind::MountedHand(_)) {
            for (_, object) in &riders {
                unique(object.get_entity())?;
            }
        }
    }
    menu_checkpoint::transfer::block::wait(&server, world.flush_entity_checkpoint(&gate, pos))
        .ok()?;
    let record = world.checkpointed_entity_record(&gate, pos, id)?;
    let mounted_leaf = if let PayloadKind::MountedHand(witness) = kind {
        Some(witness.leaf_path(world, &record)?)
    } else {
        None
    };
    let secondary = match kind {
        PayloadKind::ReplaceVillager(_, source, expected) => {
            let mutation = source.try_checkpoint_mutation()?;
            if source.is_removed()
                || !source.is_alive()
                || source.has_vehicle()
                || source.has_passengers()
                || !std::ptr::eq(world, source.world.load().as_ref())
                || source.entity_uuid == id
                || block.is_some()
            {
                return None;
            }
            let source_pos = source.chunk_pos.load();
            for candidate in server
                .worlds
                .load()
                .iter()
                .filter(|candidate| candidate.level.level_folder.root_folder == *root)
            {
                let (live, dormant) = candidate.entity_uuid_locations(source.entity_uuid)?;
                if !dormant.is_empty()
                    || if std::ptr::eq(world, candidate.as_ref()) {
                        live.as_slice() != [source_pos]
                    } else {
                        !live.is_empty()
                    }
                {
                    return None;
                }
            }
            menu_checkpoint::transfer::block::wait(
                &server,
                world.flush_entity_checkpoint(&gate, source_pos),
            )
            .ok()?;
            let source_record =
                world.checkpointed_entity_record(&gate, source_pos, source.entity_uuid)?;
            if *expected != source_record || source_record.get("Passengers").is_some() {
                return None;
            }
            Some((source, source_pos, source_record, mutation))
        }
        _ => None,
    };

    let (mut saved, prepared) = prepare_actor(
        actor.custom_data(),
        kind,
        player.map(|player| player.inventory().as_ref()),
        slots,
        payload.as_ref(),
        &edits,
        || actor.is_removed(),
    )?;
    let rider_state = if let Some((edit, rider_kind)) = rider {
        let current = edit.rider.custom_data().try_lock().ok()?;
        if !actor_matches(&current, rider_kind, Some(&edit.state), &[]) {
            return None;
        }
        let mut next = current.clone();
        commit_actor(&mut next, rider_kind, Some(edit.state.clone()), Vec::new());
        Some((edit.rider.entity_uuid, current, next))
    } else {
        None
    };
    let mut replacement = saved.clone();
    commit_actor(&mut replacement, kind, payload, edits);
    let dimension = menu_checkpoint::dimension_key(world)?;
    let path = saved_data::world_save_path(world);
    let mut transfer = Transfer {
        id: Uuid::new_v4(),
        edits: Vec::new(),
    };
    let retire = matches!(kind, PayloadKind::RemoveRoot(_));
    if let PayloadKind::RemoveRoot(expected) = kind {
        if *expected != record || record.get("Passengers").is_some() {
            return None;
        }
        transfer.edits.push(TransferEdit {
            target: Target::Entity(id),
            before: Some(entity::encode(&dimension, id, &record)?),
            after: None,
        });
    } else {
        let mut after_record = if let Some(leaf) = &mounted_leaf {
            mounted_hand::edit_record(&record, leaf, actor.entity_uuid, &saved, &replacement)?
        } else if let Some((id, current, next)) = &rider_state {
            mounted_record_after(&record, (&saved, &replacement), (*id, current, next))?
        } else {
            actor_record_after(&record, &saved, &replacement)?
        };
        if let PayloadKind::ManagedMob(guard) = kind {
            guard.update_hands(&mut after_record)?;
        }
        // A changed managed inventory needs a changed backing record.
        if record != after_record {
            transfer
                .edits
                .push(actor_entity_edit(&dimension, &record, &after_record)?);
        } else if external.is_some() {
            return None;
        }
    }
    if let Some((source, _, record, _)) = &secondary {
        transfer.edits.push(TransferEdit {
            target: Target::Entity(source.entity_uuid),
            before: Some(entity::encode(&dimension, source.entity_uuid, record)?),
            after: None,
        });
    }
    let external_call = external.is_some();
    let (checkpoint, metadata) =
        if let (Some(player), Some(prepared), Some(save)) = (player, prepared.as_ref(), save) {
            let (checkpoint, metadata) =
                direct_player_checkpoint(player, prepared, save, slots, path.clone())?;
            (Some(checkpoint), Some(metadata))
        } else {
            (external, None)
        };
    if let Some(checkpoint) = checkpoint {
        if checkpoint.path != path || server.player_data_storage.save_root()? != root {
            return None;
        }
        // The caller owns the inventory/cursor and save fences. Flush the exact
        // preimage before recording a decision involving either participant.
        let before = server
            .player_data_storage
            .save_menu_preimage(
                &checkpoint.player,
                checkpoint.before_order,
                checkpoint.before_nbt,
            )
            .ok()?;
        if Image::from_nbt(checkpoint.player, &before)?.encode()? != checkpoint.before {
            return None;
        }
        transfer.edits.push(TransferEdit {
            target: Target::Player(checkpoint.player),
            before: Some(checkpoint.before),
            after: Some(checkpoint.after),
        });
    }
    transfer.edits.extend(publications);
    let publish = || {
        if external_call {
            saved_data::acknowledge_external_checkpoint();
        }
        if retire {
            actor
                .removed
                .store(true, std::sync::atomic::Ordering::Release);
        } else {
            *saved = replacement;
        }
        drop(saved);
        if let PayloadKind::ManagedMob(guard) = kind {
            guard.publish_hands();
        }
        if let Some((_, mut current, next)) = rider_state {
            *current = next;
        }
        if let Some((source, _, _, _)) = &secondary {
            source
                .removed
                .store(true, std::sync::atomic::Ordering::Release);
        }
        if let Some(prepared) = prepared {
            prepared.commit(slots);
        }
        if let (Some(player), Some(metadata)) = (player, metadata) {
            player.menu_checkpoint.store(metadata);
        }
    };
    let storage = LiveEntityStorage {
        server: &server,
        world,
        gate: &gate,
        pos,
        id,
        dimension: dimension.clone(),
    };
    if let Some(block) = block {
        let position = block.position;
        let pos = [position.0.x, position.0.y, position.0.z];
        let state = block.before.state;
        let ((), change) = world.with_block_checkpoint(&gate, position, |checkpoint| {
            let (mut storage, edit) = LiveCellStorage::prepare(
                &server,
                checkpoint,
                dimension,
                pos,
                block.before,
                state,
                Some(block.after),
                storage,
            )?;
            if let Some(edit) = edit {
                transfer.edits.push(edit);
            }
            commit_actor_decision(&path, &transfer, &mut storage)?;
            publish();
            Some(())
        })?;
        debug_assert!(change.is_none());
    } else {
        let mut storage = MobReplacementStorage {
            primary: storage,
            secondary: secondary
                .as_ref()
                .map(|(source, pos, _, _)| LiveEntityStorage {
                    server: &server,
                    world,
                    gate: &gate,
                    pos: *pos,
                    id: source.entity_uuid,
                    dimension: dimension.clone(),
                }),
        };
        let mut storage = PublicationStorage {
            world,
            server: &server,
            edits: &transfer.edits,
            inner: &mut storage,
        };
        if matches!(
            kind,
            PayloadKind::ManagedMob(_)
                | PayloadKind::ReplaceVillager(..)
                | PayloadKind::RemoveRoot(_)
        ) {
            // The archive, when present, was planned from the same live
            // snapshot as the mob. The journal flush also persists that edit.
            match saved_data::commit_transfer(&path, &transfer, &mut storage) {
                TransferOutcome::Rejected(_) => return None,
                TransferOutcome::CommittedPending(_) => {
                    saved_data::fail_stop("mob transfer requires recovery")
                }
                TransferOutcome::Applied => {}
            }
        } else {
            commit_actor_decision(&path, &transfer, &mut storage)?;
        }
        publish();
    }
    Some(())
}
