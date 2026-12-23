//! The paid native carrier is one participant with its registered archive and actual player.
use pumpkin_core::entity::vehicle::minecart::{AbstractMinecart, MinecartType};
use pumpkin_nbt::{compound::NbtCompound, tag::NbtTag};
use std::sync::atomic::Ordering;

use super::{
    BlockPos, BlockStateId, Edit, EntityBase, Image, ItemStack, Player, PlayerInventory,
    PublicationStorage, TransferEdit, World, capture_transfer, commit_actor_decision,
    direct_player_checkpoint, entity, menu_checkpoint, plan_give, prepare, same, saved_data,
    spawn_from_player_at, sync_give,
};

fn supported_carrier_record(record: &NbtCompound, chassis: MinecartType) -> bool {
    // Entity command Tags belong to the retiring cart, not its portable cargo.
    let expected_inventory = if chassis == MinecartType::Chest {
        record.get_list("Items").is_some()
    } else {
        record.get("Items").is_none()
    };
    expected_inventory
        && !([
            "LootTable",
            "LootTableSeed",
            "PumpkinPrivateContainerOwner",
            "DisplayState",
            "DisplayOffset",
        ]
        .iter()
        .any(|key| record.get(key).is_some())
            || record.get_bool("Invulnerable").unwrap_or(false)
            || record.get_bool("NoGravity").unwrap_or(false))
}

fn chest_image(slots: &[ItemStack]) -> Vec<NbtTag> {
    slots
        .iter()
        .enumerate()
        .filter_map(|(slot, stack)| {
            let mut tag = stack.to_nbt()?;
            tag.put_byte("Slot", slot as i8);
            Some(NbtTag::Compound(tag))
        })
        .collect()
}

/// A released Chest Minecart's own inventory is not part of the mounted body.
/// Discarding its chassis scatters that inventory at the cart, once.
fn settle_chassis(
    world: &World,
    cart: &AbstractMinecart,
    record: &NbtCompound,
    commit: impl FnOnce(Vec<TransferEdit>) -> Option<()>,
) -> Option<()> {
    if cart.minecart_type() != MinecartType::Chest {
        return commit(Vec::new());
    }
    let inventory = cart.checkpoint_container_inventory()?;
    let saved = record.get_list("Items")?;
    let position = cart.get_entity().block_pos.load();
    let mut commit = Some(commit);
    inventory
        .try_update_inventory(&mut |current, next| {
            if current.len() != 27 || saved != chest_image(current).as_slice() {
                return false;
            }
            let present = current.iter().filter(|item| !item.is_empty());
            let children = crate::block_output::plan_ground_items(
                world,
                present.clone().count(),
                present.map(|item| Some((World::block_drop_position(&position), item.clone()))),
            );
            let Some(outputs) = children.and_then(|drops| {
                drops
                    .iter()
                    .map(super::publication)
                    .collect::<Option<Vec<_>>>()
            }) else {
                return false;
            };
            if commit.take().and_then(|commit| commit(outputs)).is_none() {
                return false;
            }
            next.fill(ItemStack::EMPTY.clone());
            true
        })
        .then_some(())
}

fn can_pickup(player: &Player, world: &World, cart: &AbstractMinecart) -> bool {
    matches!(
        cart.minecart_type(),
        MinecartType::Rideable | MinecartType::Chest | MinecartType::Furnace
    ) && !(player.is_spectator()
        || !player.living_entity.is_alive()
        || player.get_entity().is_removed()
        || !std::ptr::eq(world, player.world().as_ref())
        || !player.can_interact_with_entity(cart, 1.0))
}

pub fn capture(
    world: &World,
    player: &Player,
    cart: &AbstractMinecart,
    slot: usize,
    wrench: &ItemStack,
    plan: impl FnOnce() -> Option<(TransferEdit, ItemStack)>,
) -> bool {
    let Some(server) = world.server.upgrade() else {
        return false;
    };
    if server.player_data_storage.save_root()
        != Some(world.level.level_folder.root_folder.as_path())
        || saved_data::external_checkpoint().is_some()
        || crate::interaction::has_staged_hand_use(player)
    {
        return false;
    }
    let Some(gate) = world.try_entity_checkpoint() else {
        return false;
    };
    let actor = cart.get_entity();
    let result = server
        .player_data_storage
        .with_transfer_save(player, |save| {
            if !can_pickup(player, world, cart) {
                return None;
            }
            let image = Image::from_nbt(player.gameprofile.id, &save.nbt)?;
            if !same(image.slots.get(slot)?, wrench)
                || (slot != PlayerInventory::OFF_HAND_SLOT && slot != usize::from(image.selected))
            {
                return None;
            }
            let mutation = actor.try_checkpoint_mutation()?;
            if !actor.is_alive()
                || actor.is_removed()
                || actor.get_vehicle().is_some()
                || actor.has_passengers()
                || !std::ptr::eq(actor.world.load().as_ref(), world)
                || !std::ptr::eq(
                    world.get_entity_by_uuid(actor.entity_uuid)?.get_entity(),
                    actor,
                )
            {
                return None;
            }
            let (mut storage, record) = entity::checkpoint_root(&server, world, &gate, actor)?;
            if !supported_carrier_record(&record, cart.minecart_type()) {
                return None;
            }
            let creative = player.is_creative();
            let (archive, item) = plan()?;
            let (edits, outputs) = plan_give(world, player, &image, &item, true)?;
            let prepared = prepare(player.inventory(), &edits)?;
            if !prepared.matches_image(&image)
                || player.is_creative() != creative
                || (slot != PlayerInventory::OFF_HAND_SLOT
                    && slot != usize::from(prepared.inventory.get_selected_slot()))
            {
                return None;
            }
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
            transfer.edits.push(archive);
            transfer.edits.extend(outputs);
            settle_chassis(world, cart, &record, |drops| {
                transfer.edits.extend(drops);
                let mut storage = PublicationStorage {
                    world,
                    server: &server,
                    edits: &transfer.edits,
                    inner: &mut storage,
                };
                commit_actor_decision(&path, &transfer, &mut storage)?;
                actor.removed.store(true, Ordering::Release);
                Some(())
            })?;
            player.menu_checkpoint.store(metadata);
            prepared.commit(&edits);
            drop(mutation);
            Some(edits)
        });
    if result.is_some() {
        actor.remove();
    }
    sync_give(player, result)
}

#[allow(clippy::too_many_arguments)]
pub fn restore(
    world: &World,
    player: &Player,
    hands: crate::interaction::ItemHands,
    position: BlockPos,
    state: BlockStateId,
    held: ItemStack,
    archive: TransferEdit,
    output: TransferEdit,
) -> Option<()> {
    if saved_data::external_checkpoint().is_some() || held.is_empty() {
        return None;
    }
    let creative = player.is_creative();
    let slot = hands.held_slot();
    let replacement = if creative {
        held.clone()
    } else {
        held.copy_with_count(held.item_count.checked_sub(1)?)
    };
    let edit = Edit {
        slot,
        expected: held,
        replacement,
    };
    spawn_from_player_at(
        world,
        player,
        &[edit],
        || Some(vec![archive, output]),
        Some(hands),
        (slot != PlayerInventory::OFF_HAND_SLOT).then_some(slot),
        Some((position, state, creative)),
    )
}

/// Settle the placed cart and owned archive (or one loose item) through the
/// same paid native dispenser slot as other content outputs.
pub fn dispense(
    world: &World,
    source: (moddedmc_api::Pos, BlockStateId, u32),
    expected: ItemStack,
    required: &[(BlockPos, BlockStateId)],
    outputs: &[TransferEdit],
) -> Option<()> {
    let server = world.server.upgrade()?;
    let gate = world.try_entity_checkpoint()?;
    let mut block = menu_checkpoint::transfer::block::BlockStorage {
        server: &server,
        root: &world.level.level_folder.root_folder,
    };
    let mut storage = PublicationStorage {
        world,
        server: &server,
        edits: outputs,
        inner: &mut block,
    };
    crate::containers::dispense_from(
        world,
        &server,
        &gate,
        source,
        expected,
        required,
        outputs,
        &mut storage,
    )
    .then_some(())
}
