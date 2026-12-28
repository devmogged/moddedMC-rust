//! Guarded combined death-claim settlement and exact player inventory retirement.
use super::{
    EntityBase, Image, ItemStack, Player, PlayerInventory, Target, Transfer, TransferEdit, Uuid,
    World, complete_archive, menu_checkpoint, prepare, same, saved_data,
};

/// A death claim retires all native inventory slots (including vanishing
/// stacks), but preserves the cursor and selected slot. The archive record
/// and this player image share a single durable transfer decision.
pub fn death_claim_transfer(
    before: &Image,
    drops: &[pumpkin_core::entity::player::PlayerInventoryDrop],
    inventories: &[TransferEdit],
    key: String,
    expected: Option<Vec<u8>>,
    replacement: Vec<u8>,
) -> Option<(Transfer, Image)> {
    if (drops.is_empty() && inventories.is_empty())
        || before.slots.len() != 41
        || expected.as_ref() == Some(&replacement)
    {
        return None;
    }
    let mut seen = [false; 41];
    for drop in drops {
        let slot = usize::try_from(drop.slot).ok()?;
        if drop.stack.is_empty()
            || std::mem::replace(seen.get_mut(slot)?, true)
            || !same(before.slots.get(slot)?, &drop.stack)
        {
            return None;
        }
    }
    if before.slots.iter().zip(seen).any(|(stack, present)| {
        pumpkin_core::entity::player::PlayerInventoryDrop::would_drop(stack) != present
    }) {
        return None;
    }
    let after = Image {
        player: before.player,
        revision: before.revision.checked_add(1)?,
        selected: before.selected,
        slots: vec![ItemStack::EMPTY.clone(); 41],
        cursor: before.cursor.clone(),
        paid_grid: before.paid_grid.clone(),
    };
    let mut transfer = Transfer {
        id: Uuid::new_v4(),
        edits: vec![
            TransferEdit {
                target: Target::Archive(key),
                before: expected,
                after: Some(replacement),
            },
            TransferEdit {
                target: Target::Player(before.player),
                before: Some(before.encode()?),
                after: Some(after.encode()?),
            },
        ],
    };
    transfer.edits.extend_from_slice(inventories);
    Some((transfer, after))
}

/// Commit a claim while the full death inventory is still owned by the player.
/// The native hook must suppress its normal removal and drops on success.
pub fn commit_death_claim(
    world: &World,
    player: &Player,
    drops: &[pumpkin_core::entity::player::PlayerInventoryDrop],
    inventories: &[TransferEdit],
    key: String,
    expected: Option<Vec<u8>>,
    replacement: Vec<u8>,
) -> Option<()> {
    let server = world.server.upgrade()?;
    if *server.player_data_storage.save_root()? != world.level.level_folder.root_folder
        || player.get_entity().is_removed()
        || !std::ptr::eq(world, player.world().as_ref())
        || crate::interaction::has_staged_hand_use(player)
    {
        return None;
    }
    server
        .player_data_storage
        .with_transfer_save(player, |save| {
            let mut prepared = prepare(player.inventory(), &[])?;
            let id = player.gameprofile.id;
            let before = Image::from_nbt(id, &save.nbt)?;
            if !prepared.matches_image(&before)
                || menu_checkpoint::metadata(&save.nbt)? != save.predecessor
            {
                return None;
            }
            let (transfer, after) = super::death_claim_transfer(
                &before,
                drops,
                inventories,
                key,
                expected,
                replacement,
            )?;
            let mut nbt = save.nbt.clone();
            after.write_nbt(&mut nbt)?;
            let metadata = menu_checkpoint::metadata(&nbt)?;
            let persisted = server
                .player_data_storage
                .save_menu_preimage(&id, save.before_order, save.nbt.clone())
                .ok()?;
            if Image::from_nbt(id, &persisted)?.encode()? != before.encode()? {
                return None;
            }
            complete_archive(saved_data::commit_transfer(
                &saved_data::world_save_path(world),
                &transfer,
                &mut menu_checkpoint::transfer::player::PlayerStorage(&server.player_data_storage),
            ))?;
            // Nothing fallible remains after the durable decision. Keep the save
            // fence until the live inventory and its checkpoint match disk.
            player.menu_checkpoint.store(metadata);
            prepared.main.fill(ItemStack::EMPTY.clone());
            for slot in PlayerInventory::MAIN_SIZE..=PlayerInventory::OFF_HAND_SLOT {
                prepared
                    .equipment
                    .equipment
                    .remove(&prepared.inventory.equipment_slots[&slot]);
            }
            Some(())
        })
}
