//! Existing player hand callback and mob capture settlement paths.

use super::{
    BlockStateId, Edit, EntityBase, Image, InteractionEntity, ItemStack, NbtCompound, NbtTag,
    PayloadKind, Player, PlayerInventory, PublicationStorage, RiderEdit, Str, Transfer,
    TransferEdit, World, abi, actor_block_edit, commit_actor_decision, compare_block,
    direct_player_checkpoint, durable_actor_compare, entity, managed_mob, menu_checkpoint,
    mounted_hand, parse_stack, payload_tag, plan_give, prepare, same, saved_data, sync_give,
};
use pumpkin_core::entity::decoration::display::ItemDisplayEntity;

pub(super) fn hand_block_edit(slot: usize, expected: Str, replacement: Str) -> Option<Edit> {
    let expected = parse_stack(expected)?;
    let replacement = parse_stack(replacement)?;
    if same(&expected, &replacement)
        || (!replacement.is_empty() && replacement.item_count > replacement.get_max_stack_size())
    {
        return None;
    }
    Some(Edit {
        slot,
        expected,
        replacement,
    })
}

#[allow(clippy::too_many_arguments)]
pub fn compare_callback_hand(
    world: &World,
    player: &Player,
    slot: usize,
    expected: Str,
    replacement: Str,
    cell: &abi::ContentEntityEdit,
    destination: Option<BlockStateId>,
    staged: &crate::interaction::TransactionAccess,
) -> bool {
    let Some(edit) = hand_block_edit(slot, expected, replacement) else {
        return false;
    };
    let Some(block) = actor_block_edit(cell) else {
        return false;
    };
    let destination = destination.unwrap_or(block.before.state);
    if (block.before.state == destination && block.before.entity.as_ref() == Some(&block.after))
        || compare_block(
            world,
            player,
            block,
            destination,
            std::slice::from_ref(&edit),
            staged,
            None,
        )
        .is_none()
    {
        return false;
    }
    player.sync_hand_slot(edit.slot, edit.replacement);
    true
}

fn hand_entity_edits(
    slot: usize,
    expected: Str,
    replacement: Str,
    payload: &abi::ActorPayloadEdit,
) -> Option<(Edit, (NbtTag, NbtTag))> {
    let edit = hand_block_edit(slot, expected, replacement)?;
    let before = payload_tag(payload.expected)?;
    let after = payload_tag(payload.replacement)?;
    (before != after).then_some((edit, (before, after)))
}

/// Use the initiating hand's currency to plan any shortfall against the
/// exact saved player inventory. Each debit preserves stack components.
pub(super) fn extend_hand_debit(
    image: &Image,
    hand: Edit,
    mut additional: u32,
) -> Option<Vec<Edit>> {
    if additional != 0 && (hand.expected.is_empty() || !hand.replacement.is_empty()) {
        return None;
    }
    let slot = hand.slot;
    let item = hand.expected.item;
    let mut edits = vec![hand];
    for index in
        (0..PlayerInventory::MAIN_SIZE).chain(std::iter::once(PlayerInventory::OFF_HAND_SLOT))
    {
        if additional == 0 {
            break;
        }
        let stack = image.slots.get(index)?;
        if index == slot || stack.item != item || stack.is_empty() {
            continue;
        }
        let amount = u8::try_from(additional.min(u32::from(stack.item_count))).ok()?;
        additional -= u32::from(amount);
        edits.push(Edit {
            slot: index,
            expected: stack.clone(),
            replacement: stack.copy_with_count(stack.item_count - amount),
        });
    }
    (additional == 0).then_some(edits)
}

/// Plan the return against the inventory after the hand debit, then turn the
/// result back into exact comparisons against the original live inventory.
/// Only complete, native-canonical count-one chest equipment (or empty).
fn mob_hand_edits(
    world: &World,
    player: &Player,
    mut image: Image,
    hand: Edit,
    credit: &ItemStack,
) -> Option<(Vec<Edit>, Vec<TransferEdit>)> {
    let slot = image.slots.get_mut(hand.slot)?;
    if !same(slot, &hand.expected) {
        return None;
    }
    *slot = hand.replacement.clone();
    let (mut edits, publications) = if credit.is_empty() {
        (Vec::new(), Vec::new())
    } else {
        plan_give(world, player, &image, credit, true)?
    };
    if let Some(edit) = edits.iter_mut().find(|edit| edit.slot == hand.slot) {
        edit.expected = hand.expected;
    } else {
        edits.push(hand);
    }
    Some((edits, publications))
}

#[allow(clippy::too_many_arguments)]
pub fn compare_mob_hand(
    world: &World,
    player: &Player,
    target: &dyn EntityBase,
    expected: Str,
    replacement: Str,
    credit: Str,
    payload: &abi::ActorPayloadEdit,
    additional_debit: u32,
    archive: Option<TransferEdit>,
    staged: crate::interaction::TransactionHand,
    equipment: Option<&abi::MobHandEquipmentEdit>,
) -> bool {
    let (
        Some(kind),
        Some(living),
        Some(expected),
        Some(replacement),
        Some(credit),
        Some(before),
        Some(after),
        Some(server),
    ) = (
        crate::mobs::registered_kind(target),
        target.get_living_entity(),
        parse_stack(expected),
        parse_stack(replacement),
        parse_stack(credit),
        payload_tag(payload.expected),
        payload_tag(payload.replacement),
        world.server.upgrade(),
    )
    else {
        return false;
    };
    let equipment = match equipment.map(managed_mob::HandEdit::parse) {
        Some(Some(edit)) if target.get_mob().is_some() => Some(edit),
        Some(_) => return false,
        None => None,
    };
    if (before == after
        && !equipment
            .as_ref()
            .is_some_and(managed_mob::HandEdit::changes_stack))
        || (additional_debit != 0 && !credit.is_empty())
        || replacement.item_count > replacement.get_max_stack_size()
        || credit.item_count > credit.get_max_stack_size()
        || saved_data::external_checkpoint().is_some()
    {
        return false;
    }
    let actor = target.get_entity();
    let guard =
        managed_mob::Admission::new(kind, living, actor.pos.load()).with_hand(equipment.as_ref());
    let result = server
        .player_data_storage
        .with_transfer_save(player, |save| {
            if player.get_entity().is_removed()
                || !std::ptr::eq(world, player.world().as_ref())
                || !staged.matches(player, staged.slot, &expected)
            {
                return None;
            }
            let image = Image::from_nbt(player.gameprofile.id, &save.nbt)?;
            let hand = Edit {
                slot: staged.slot,
                expected,
                replacement,
            };
            let (edits, mut publications) = if additional_debit == 0 {
                mob_hand_edits(world, player, image, hand, &credit)?
            } else {
                (
                    extend_hand_debit(&image, hand, additional_debit)?,
                    Vec::new(),
                )
            };
            publications.extend(archive);
            durable_actor_compare(
                world,
                actor,
                PayloadKind::ManagedMob(guard),
                Some(player),
                &edits,
                Some((before, after)),
                Vec::new(),
                Some(save),
                None,
                None,
                publications,
            )?;
            for edit in &edits {
                staged.mirror(edit.slot, &edit.replacement);
            }
            Some(edits)
        });
    sync_give(player, result)
}

#[allow(clippy::too_many_arguments)]
pub fn compare_callback_entity(
    world: &World,
    player: &Player,
    target: &dyn EntityBase,
    slot: usize,
    expected: Str,
    replacement: Str,
    payload: &abi::ActorPayloadEdit,
    staged: crate::interaction::TransactionHand,
) -> bool {
    let kind = if crate::mobs::registered_kind(target).is_some() {
        PayloadKind::Mob
    } else if target.cast_any().is::<InteractionEntity>()
        && crate::native_entity::use_callback(target).is_some()
    {
        PayloadKind::Actor
    } else {
        return false;
    };
    let (Some((edit, payload)), Some(server)) = (
        hand_entity_edits(slot, expected, replacement, payload),
        world.server.upgrade(),
    ) else {
        return false;
    };
    if saved_data::external_checkpoint().is_some() {
        return false;
    }
    let actor = target.get_entity();
    let mounted = if matches!(kind, PayloadKind::Mob) && actor.has_vehicle() {
        let Some(witness) = mounted_hand::Witness::capture(world, target) else {
            return false;
        };
        Some(witness)
    } else {
        None
    };
    let kind = mounted.as_ref().map_or(kind, PayloadKind::MountedHand);
    let seated_pickup = matches!(kind, PayloadKind::Actor)
        && edit.expected.is_empty()
        && !edit.replacement.is_empty()
        && edit.replacement.item_count == 1;
    let carrier = seated_pickup
        .then(|| actor.get_vehicle())
        .flatten()
        .filter(|vehicle| vehicle.cast_any().is::<ItemDisplayEntity>());
    let result = server
        .player_data_storage
        .with_transfer_save(player, |save| {
            if player.get_entity().is_removed()
                || !std::ptr::eq(world, player.world().as_ref())
                || !staged.matches(player, edit.slot, &edit.expected)
            {
                return None;
            }
            let nested = carrier.as_ref().map(|_| RiderEdit {
                rider: actor,
                state: payload.clone(),
            });
            // A seated native actor is still part of its display's saved
            // Passengers tree. Compare that exact leaf and the paid hand in
            // one decision; a rejected click does not dismount it first.
            let (root, mode, root_payload) = match (carrier.as_ref(), nested.as_ref()) {
                (Some(carrier), Some(nested)) => {
                    (carrier.get_entity(), PayloadKind::SeatedActor(nested), None)
                }
                _ => (actor, kind, Some(payload)),
            };
            durable_actor_compare(
                world,
                root,
                mode,
                Some(player),
                std::slice::from_ref(&edit),
                root_payload,
                Vec::new(),
                Some(save),
                None,
                None,
                Vec::new(),
            )?;
            staged.mirror(edit.slot, &edit.replacement);
            Some(())
        });
    if result.is_none() {
        return false;
    }
    player.sync_hand_slot(edit.slot, edit.replacement);
    true
}

fn capture_slot(slots: &[ItemStack], selected: usize) -> Option<usize> {
    let main = slots.get(..PlayerInventory::MAIN_SIZE)?;
    if main.get(selected)?.is_empty() {
        Some(selected)
    } else {
        main.iter().position(ItemStack::is_empty)
    }
}

pub fn capture_transfer(
    record: &NbtCompound,
    dimension: &str,
    player: TransferEdit,
) -> Option<Transfer> {
    let id = record.get_uuid("UUID")?;
    let mut transfer =
        crate::entities::death_drop_transfer(id, entity::encode(dimension, id, record)?, &[])?;
    transfer.edits.push(player);
    Some(transfer)
}

#[derive(Clone, Copy)]
pub enum CaptureDestination {
    Inventory(Option<crate::interaction::TransactionHand>),
    Container(crate::interaction::TransactionHand),
}

impl CaptureDestination {
    const fn hand(self) -> Option<crate::interaction::TransactionHand> {
        match self {
            Self::Inventory(hand) => hand,
            Self::Container(hand) => Some(hand),
        }
    }

    fn plan(
        self,
        world: &World,
        player: &Player,
        image: Image,
        filled: ItemStack,
    ) -> Option<(Vec<Edit>, Vec<TransferEdit>)> {
        let slot = match self {
            Self::Inventory(_) => capture_slot(&image.slots, usize::from(image.selected))?,
            Self::Container(hand) => hand.slot,
        };
        let expected = image.slots.get(slot)?.clone();
        if matches!(self, Self::Container(_)) {
            if expected.is_empty() {
                return None;
            }
            if expected.item_count > 1 {
                let replacement = expected.copy_with_count(expected.item_count - 1);
                let edit = Edit {
                    slot,
                    expected,
                    replacement,
                };
                return mob_hand_edits(world, player, image, edit, &filled);
            }
        }
        Some((
            vec![Edit {
                slot,
                expected,
                replacement: filled,
            }],
            Vec::new(),
        ))
    }
}

pub fn capture_callback_mob(
    world: &World,
    player: &Player,
    target: &dyn EntityBase,
    destination: CaptureDestination,
    encode: impl FnOnce(&[u8]) -> Option<ItemStack>,
) -> bool {
    let actor = target.get_entity();
    let Some(living) = target.get_living_entity() else {
        return false;
    };
    let Some(server) = world.server.upgrade() else {
        return false;
    };
    if server.player_data_storage.save_root()
        != Some(world.level.level_folder.root_folder.as_path())
        || saved_data::external_checkpoint().is_some()
    {
        return false;
    }
    let Some(gate) = world.try_entity_checkpoint() else {
        return false;
    };
    let result = server
        .player_data_storage
        .with_transfer_save(player, |save| {
            if player.get_entity().is_removed() || !std::ptr::eq(world, player.world().as_ref()) {
                return None;
            }
            let image = Image::from_nbt(player.gameprofile.id, &save.nbt)?;
            if let Some(hand) = destination.hand()
                && !hand.matches(player, hand.slot, image.slots.get(hand.slot)?)
            {
                return None;
            }
            let mutation = actor.try_checkpoint_mutation()?;
            if !living.is_alive()
                || actor.removed.load(std::sync::atomic::Ordering::Acquire)
                || actor.get_vehicle().is_some()
                || actor.has_passengers()
                || actor.pose.load() == pumpkin_data::entity::EntityPose::Sleeping
                || !std::ptr::eq(world, actor.world.load().as_ref())
            {
                return None;
            }
            let (mut storage, record) = entity::checkpoint_root(&server, world, &gate, actor)?;
            // The planner receives the same root record as the journal, minus an empty passenger list.
            let mut snapshot = record.clone();
            snapshot.child_tags.remove("Passengers");
            let bytes = pumpkin_nbt::Nbt::from(snapshot).write_canonical();
            if bytes.len() > abi::MAX_STACK_BYTES {
                return None;
            }
            let filled =
                encode(&bytes).filter(|stack| stack.item_count == 1 && !stack.is_empty())?;
            let (edits, publications) = destination.plan(world, player, image, filled)?;
            let prepared = prepare(player.inventory(), &edits)?;
            let path = saved_data::world_save_path(world);
            let (checkpoint, metadata) =
                direct_player_checkpoint(player, &prepared, save, &edits, path.clone())?;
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
            let mut transfer = capture_transfer(
                &record,
                &storage.dimension,
                menu_checkpoint::transfer::block::player_participant(
                    checkpoint.player,
                    checkpoint.before,
                    checkpoint.after,
                ),
            )?;
            transfer.edits.extend(publications);
            let mut storage = PublicationStorage {
                world,
                server: &server,
                edits: &transfer.edits,
                inner: &mut storage,
            };
            commit_actor_decision(&path, &transfer, &mut storage)?;
            player.menu_checkpoint.store(metadata);
            prepared.commit(&edits);
            if let Some(hand) = destination.hand() {
                for edit in &edits {
                    hand.mirror(edit.slot, &edit.replacement);
                }
            }
            actor
                .removed
                .store(true, std::sync::atomic::Ordering::Release);
            drop(mutation);
            Some(edits)
        });
    if result.is_some() {
        actor.remove();
    }
    sync_give(player, result)
}
