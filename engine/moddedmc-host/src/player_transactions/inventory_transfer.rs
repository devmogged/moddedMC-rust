//! Guarded native, menu, catalogue and linked player inventory transfers.

use super::{
    Edit, EntityBase, Image, ItemStack, Player, PlayerInventory, Prepared, PublicationStorage,
    ReplayError, Storage, Target, Transfer, TransferEdit, TransferOutcome, World, abi,
    apply_archive_slot_edits, commit_with_publications, give_batch, menu_checkpoint, parse_edits,
    plan_give, plan_ordinary_hand_exchange, player_block_transfer, player_drop, prepare, same,
    saved_data, sync_give,
};

/// Journal a sided native slot edit with the player's inventory or menu cursor.
pub fn transfer_native<const REMOTE: bool>(
    world: &World,
    player: &Player,
    menu: Option<((u64, u64), &ItemStack)>,
    change: &crate::containers::NativeMenuTransfer,
) -> bool {
    transfer_menu::<REMOTE>(
        world,
        player,
        menu,
        &change.moved,
        &change.player_end,
        crate::containers::MenuTarget::Native(change),
        None,
    )
}

/// Native slots and custom cells share the exact same player and open-view checks.
pub fn transfer_menu<const REMOTE: bool>(
    world: &World,
    player: &Player,
    menu: Option<((u64, u64), &ItemStack)>,
    moved: &ItemStack,
    player_end: &crate::containers::PlayerEnd,
    target: crate::containers::MenuTarget<'_>,
    device: Option<&abi::PlayerSlotEdit>,
) -> bool {
    let linked_device = target.charged_cells().is_some();
    if crate::interaction::has_staged_hand_use(player)
        || (menu.is_none() && !matches!(player_end, crate::containers::PlayerEnd::Inventory))
        || (linked_device && (device.is_none() || menu.is_none()))
    {
        return false;
    }
    settle_inventory::<REMOTE>(world, player, menu, moved, player_end, target, device)
}

/// Inventory-only transfers can pay a device cost without a second save decision.
pub fn transfer_inventory(
    world: &World,
    player: &Player,
    change: &crate::containers::NativeMenuTransfer,
    device: Option<&abi::PlayerSlotEdit>,
) -> bool {
    use crate::containers::PlayerEnd;
    if !matches!(
        change.player_end,
        PlayerEnd::Inventory | PlayerEnd::Deposit { slot: Some(_), .. }
    ) {
        return false;
    }
    settle_inventory::<false>(
        world,
        player,
        None,
        &change.moved,
        &change.player_end,
        crate::containers::MenuTarget::Native(change),
        device,
    )
}

/// Reuse the existing player/destination settlement for an explicit carried
/// slot debit with no open menu. The destination must share the player's save.
pub fn transfer_carried_deposit(
    world: &World,
    player: &Player,
    moved: &ItemStack,
    end: &crate::containers::PlayerEnd,
    target: crate::containers::MenuTarget<'_>,
) -> bool {
    matches!(
        end,
        crate::containers::PlayerEnd::Deposit { slot: Some(_), .. }
    ) && settle_inventory::<true>(world, player, None, moved, end, target, None)
}

/// Settle a real front interaction, separate from managed catalogue clicks.
pub fn transfer_player_bucket(
    world: &World,
    player: &Player,
    filled: &ItemStack,
    end: &crate::containers::PlayerEnd,
    target: crate::containers::MenuTarget<'_>,
) -> bool {
    use crate::containers::{MenuTarget, PlayerEnd};
    matches!(end, PlayerEnd::PlayerBucket { .. })
        && matches!(
            target,
            MenuTarget::Bucket(..) | MenuTarget::Cells(_) | MenuTarget::LinkedProvider { .. }
        )
        && !crate::interaction::has_staged_hand_use(player)
        && !player.is_spectator()
        && player.living_entity.is_alive()
        && settle_inventory::<false>(world, player, None, filled, end, target, None)
}

pub(super) fn append_device(slots: &mut Vec<Edit>, device: Edit) -> Option<()> {
    if device.expected.is_empty()
        || device.expected.item != device.replacement.item
        || device.expected.item_count != device.replacement.item_count
        || slots.iter().any(|edit| edit.slot == device.slot)
    {
        return None;
    }
    slots.push(device);
    Some(())
}

fn prepare_transfer_slots<'a>(
    player: &'a Player,
    image: &Image,
    slots: &mut Vec<Edit>,
    device: Option<&abi::PlayerSlotEdit>,
    staged: &crate::interaction::TransactionAccess,
) -> Option<Prepared<'a>> {
    if let Some(device) = device {
        let edit = parse_edits(std::slice::from_ref(device), false)?.pop()?;
        append_device(slots, edit)?;
    }
    let prepared = prepare(player.inventory(), slots)?;
    (prepared.matches_image(image)
        && slots
            .iter()
            .all(|edit| staged.matches(player, edit.slot, &edit.expected)))
    .then_some(prepared)
}

fn authorized_linked_bucket_view(
    player: &Player,
    menu: (u64, u64),
    player_end: &crate::containers::PlayerEnd,
    target: &crate::containers::MenuTarget<'_>,
) -> Option<crate::inventory_menu::ScreenView> {
    use crate::containers::{MenuTarget, PlayerEnd};
    if let PlayerEnd::LinkedBucketResult { quick, carried } = player_end {
        let charged = matches!(
            target,
            MenuTarget::LinkedDeviceCohort { .. } | MenuTarget::LinkedDeviceSplit { .. }
        );
        return crate::inventory_menu::linked_bucket_result_view(
            player,
            menu,
            *quick,
            charged,
            |owner| {
                let owned = |cell: &menu_checkpoint::transfer::block::ContentEntitySettlement| {
                    crate::content::block_owner(cell.expected.state.to_block()) == Some(owner)
                };
                match target {
                    MenuTarget::Cells(cells) => cells.iter().all(owned),
                    MenuTarget::LinkedRegisteredBucket {
                        local,
                        remote,
                        payer,
                    } => payer.owner != owner && local.iter().chain(*remote).all(owned),
                    MenuTarget::LinkedDeviceCohort { local, remote }
                    | MenuTarget::LinkedDeviceSplit { local, remote }
                    | MenuTarget::LinkedBucketCohort { local, remote }
                        if *carried =>
                    {
                        local.iter().chain(*remote).all(owned)
                    }
                    _ => false,
                }
            },
        );
    }
    if let PlayerEnd::LinkedCarriedDeposit { slot, filled } = *player_end {
        let (local, remote, charged) = match target {
            MenuTarget::Cells(cells) => ([].as_slice(), *cells, false),
            MenuTarget::LinkedDeviceCohort { local, remote }
            | MenuTarget::LinkedDeviceSplit { local, remote } => (*local, *remote, true),
            MenuTarget::LinkedBucketCohort { local, remote } => (*local, *remote, false),
            _ => return None,
        };
        return crate::inventory_menu::linked_bucket_deposit_view(
            player,
            menu,
            slot,
            filled,
            charged,
            |owner| {
                local.iter().chain(remote).all(|cell| {
                    crate::content::block_owner(cell.expected.state.to_block()) == Some(owner)
                })
            },
        );
    }
    None
}

fn authorized_menu_transfer_view(
    player: &Player,
    menu: (u64, u64),
    source: &ItemStack,
    player_end: &crate::containers::PlayerEnd,
    target: &crate::containers::MenuTarget<'_>,
) -> Option<crate::inventory_menu::ScreenView> {
    use crate::containers::{MenuTarget, PlayerEnd};
    if matches!(
        player_end,
        PlayerEnd::LinkedBucketResult { .. } | PlayerEnd::LinkedCarriedDeposit { .. }
    ) {
        return authorized_linked_bucket_view(player, menu, player_end, target);
    }
    if let PlayerEnd::LinkedFluidContainer { slot, fill, .. } = player_end {
        let (cells, provider) = match target {
            MenuTarget::Cells(cells) => (*cells, None),
            MenuTarget::LinkedProvider { owned, group } => (*owned, Some(group.owner)),
            _ => return None,
        };
        return crate::inventory_menu::linked_fluid_container_view(
            player,
            menu,
            *slot,
            source.item,
            *fill,
            |owner| {
                provider != Some(owner)
                    && cells.iter().all(|cell| {
                        crate::content::block_owner(cell.expected.state.to_block()) == Some(owner)
                    })
            },
        );
    }
    if let MenuTarget::LocalRegisteredCatalogueWater { owned, payer } = target {
        if !matches!(player_end, PlayerEnd::Cursor) {
            return None;
        }
        return crate::inventory_menu::local_registered_water_result_view(player, menu, |owner| {
            payer.owner != owner
                && owned.iter().all(|cell| {
                    crate::content::block_owner(cell.expected.state.to_block()) == Some(owner)
                })
        });
    }
    if let MenuTarget::Bucket(_, cells) = target {
        return crate::inventory_menu::bucket_result_view(
            player,
            menu,
            matches!(player_end, crate::containers::PlayerEnd::ExactInventory),
            |owner| {
                cells.iter().all(|cell| {
                    crate::content::block_owner(cell.expected.state.to_block()) == Some(owner)
                })
            },
        );
    }
    let owned_gesture_cells = match target {
        MenuTarget::RelayedCatalogue { local, transit } => Some((*local, *transit)),
        MenuTarget::LinkedItemPair { local, remote } => Some((*local, *remote)),
        _ => target.charged_cells(),
    };
    if let Some((local, remote)) = owned_gesture_cells {
        use crate::inventory_menu::CatalogueDeviceGesture::{
            Cursor, CursorInsert, QuickPlayer, QuickResult,
        };
        let gesture = match *player_end {
            PlayerEnd::Cursor => Cursor,
            PlayerEnd::ExactInventory => QuickResult,
            PlayerEnd::Deposit { slot: None, .. } => CursorInsert,
            PlayerEnd::Deposit {
                slot: Some(slot), ..
            } => QuickPlayer(slot),
            _ => return None,
        };
        return crate::inventory_menu::linked_catalogue_device_view(
            player,
            menu,
            gesture,
            |owner| {
                local.iter().chain(remote).all(|cell| {
                    crate::content::block_owner(cell.expected.state.to_block()) == Some(owner)
                })
            },
        );
    }
    let result = matches!(player_end, crate::containers::PlayerEnd::Result { .. });
    crate::inventory_menu::withdrawal_view(player, menu, result)
}

fn catalogue_uses_carried_bucket(
    menu: bool,
    target: &crate::containers::MenuTarget<'_>,
    image: &Image,
) -> bool {
    if !menu || !matches!(target, crate::containers::MenuTarget::Bucket(..)) {
        return false;
    }
    let plain = ItemStack::new(1, &pumpkin_data::item::Item::BUCKET);
    image.slots[..PlayerInventory::MAIN_SIZE]
        .iter()
        .any(|stack| !stack.is_empty() && stack.are_items_and_components_equal(&plain))
}

fn inventory_transfer_actor_current(
    player: &Player,
    destination: &World,
    remote: bool,
    player_end: &crate::containers::PlayerEnd,
    requires_active_survival: bool,
) -> bool {
    std::ptr::eq(destination, player.world().as_ref())
        && !player.get_entity().is_removed()
        && (!(requires_active_survival
            || matches!(
                player_end,
                crate::containers::PlayerEnd::LinkedBucketResult { .. }
                    | crate::containers::PlayerEnd::LinkedCarriedDeposit { .. }
                    | crate::containers::PlayerEnd::LinkedFluidContainer { .. }
            ))
            || (remote
                && player.gamemode.load() == pumpkin_util::GameMode::Survival
                && player.living_entity.is_alive()))
}

fn commit_inventory_transfer(
    path: &std::path::Path,
    transfer: &Transfer,
    world: &World,
    server: &pumpkin_core::server::Server,
    storage: &mut dyn Storage,
) -> bool {
    let outcome = if transfer
        .edits
        .iter()
        .any(|edit| matches!(edit.target, Target::Archive(_)))
    {
        saved_data::commit_persisted_archive_transfer(
            path,
            transfer,
            &mut PublicationStorage {
                world,
                server,
                edits: &transfer.edits,
                inner: storage,
            },
        )
    } else {
        commit_with_publications(path, transfer, world, server, storage)
    };
    match outcome {
        TransferOutcome::Rejected(_) => false,
        TransferOutcome::Applied => true,
        TransferOutcome::CommittedPending(_) => {
            saved_data::fail_stop("catalogue transfer requires recovery")
        }
    }
}

pub(super) type InventoryGates<'a> = (
    tokio::sync::MutexGuard<'a, ()>,
    Option<tokio::sync::MutexGuard<'a, ()>>,
);

// The two nonblocking entity checkpoints must both be admitted before any
// durable player image or provider edit is prepared. A failed second gate
// drops the first guard without leaving an already paid local prefix.
pub(super) fn inventory_gates<'a>(
    source: &'a World,
    destination: &'a World,
    remote: bool,
) -> Option<InventoryGates<'a>> {
    let source_gate = source.try_entity_checkpoint()?;
    let destination_gate = if remote {
        Some(destination.try_entity_checkpoint()?)
    } else {
        None
    };
    Some((source_gate, destination_gate))
}

const fn inventory_transfer_mode(
    target: &crate::containers::MenuTarget<'_>,
    remote: bool,
    device: bool,
    player_end: &crate::containers::PlayerEnd,
) -> Option<(bool, bool, bool)> {
    let requires_active_survival = target.charged_cells().is_some()
        || matches!(
            target,
            crate::containers::MenuTarget::RelayedCatalogue { .. }
        );
    let ordinary_pair = matches!(target, crate::containers::MenuTarget::LinkedItemPair { .. });
    let local_registered_water = matches!(
        target,
        crate::containers::MenuTarget::LocalRegisteredCatalogueWater { .. }
    );
    if local_registered_water
        && (remote || device || !matches!(player_end, crate::containers::PlayerEnd::Cursor))
    {
        return None;
    }
    Some((
        requires_active_survival,
        ordinary_pair,
        local_registered_water,
    ))
}

fn settle_inventory<const REMOTE: bool>(
    world: &World,
    player: &Player,
    menu: Option<((u64, u64), &ItemStack)>,
    moved: &ItemStack,
    player_end: &crate::containers::PlayerEnd,
    target: crate::containers::MenuTarget<'_>,
    device: Option<&abi::PlayerSlotEdit>,
) -> bool {
    use crate::interaction::TransactionAccess;
    let Some((server, destination, remote)) = withdrawal_worlds::<REMOTE>(world, player) else {
        return false;
    };
    let Some((requires_active_survival, ordinary_pair, local_registered_water)) =
        inventory_transfer_mode(&target, remote, device.is_some(), player_end)
    else {
        return false;
    };
    // A block use lends a detached hand. Compare it before committing and
    // mirror the debit so the caller cannot restore the pre-transfer stack.
    let Ok(staged @ (TransactionAccess::Live | TransactionAccess::Block(_))) =
        crate::interaction::transaction_hand(player)
    else {
        return false;
    };
    let view = menu.and_then(|(menu, cursor)| {
        authorized_menu_transfer_view(player, menu, moved, player_end, &target)
            .map(|view| (view, cursor))
    });
    if menu.is_some() && view.is_none() {
        return false;
    }
    let result = server
        .player_data_storage
        .with_transfer_cursor(player, |save, live_cursor, _| {
            if *server.player_data_storage.save_root()? != world.level.level_folder.root_folder
                || !inventory_transfer_actor_current(
                    player,
                    &destination,
                    remote,
                    player_end,
                    requires_active_survival,
                )
                || ordinary_pair && (player.is_spectator() || !player.living_entity.is_alive())
                || local_registered_water
                    && (player.gamemode.load() != pumpkin_util::GameMode::Survival
                        || !player.living_entity.is_alive())
            {
                return None;
            }
            if let Some((view, expected_cursor)) = &view
                && (!std::sync::Arc::ptr_eq(view, &*player.current_screen_handler.try_lock().ok()?)
                    || !same(live_cursor, expected_cursor))
            {
                return None;
            }
            let (gate, destination_gate) = inventory_gates(world, &destination, remote)?;
            let id = player.gameprofile.id;
            let mut image = Image::from_nbt(id, &save.nbt)?;
            if !same(live_cursor, &image.cursor)
                || menu_checkpoint::metadata(&save.nbt)? != save.predecessor
            {
                return None;
            }
            if catalogue_uses_carried_bucket(menu.is_some(), &target, &image) {
                return None;
            }
            let (mut slots, publications, cursor) = if local_registered_water {
                // Existing exact empty-cursor result planner checks both main
                // inventory and offhand for an actual plain carried bucket.
                let (slots, cursor) = plan_linked_bucket_result(&image, moved, false, false)?;
                (slots, Vec::new(), cursor)
            } else {
                plan_menu_transfer(&destination, player, &image, moved, player_end)?
            };
            let prepared = prepare_transfer_slots(player, &image, &mut slots, device, &staged)?;

            let before = image.encode()?;
            apply_archive_slot_edits(&mut image, &slots)?;
            image.cursor = cursor;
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

            if !commit_catalogue_peer(
                world,
                &server,
                &gate,
                (&destination, destination_gate.as_ref()),
                target,
                player_block_transfer(id, before, after, None),
                publications,
            ) {
                return None;
            }
            player.menu_checkpoint.store(metadata);
            *live_cursor = image.cursor;
            prepared.commit(&slots);
            for edit in &slots {
                staged.mirror(edit.slot, &edit.replacement);
            }
            Some(slots)
        });
    sync_give(player, result)
}

pub(super) type WorldFence<'a, 'g> = (&'a World, Option<&'a tokio::sync::MutexGuard<'g, ()>>);

struct SplitCatalogueStorage<'a> {
    local_dimension: &'a str,
    remote_dimension: &'a str,
    local: &'a mut dyn Storage,
    remote: &'a mut dyn Storage,
}

impl SplitCatalogueStorage<'_> {
    fn for_target(&mut self, target: &Target) -> Result<&mut dyn Storage, ReplayError> {
        if matches!(target, Target::Player(_)) {
            return Ok(&mut *self.local);
        }
        let Target::Cell { dimension, .. } = target else {
            return Err(ReplayError::Unavailable);
        };
        if dimension == self.local_dimension {
            Ok(&mut *self.local)
        } else if dimension == self.remote_dimension {
            Ok(&mut *self.remote)
        } else {
            Err(ReplayError::Unavailable)
        }
    }
}

impl Storage for SplitCatalogueStorage<'_> {
    fn read(&mut self, target: &Target) -> Result<Option<Vec<u8>>, ReplayError> {
        self.for_target(target)?.read(target)
    }

    fn apply(&mut self, edit: &TransferEdit) -> Result<(), ReplayError> {
        self.for_target(&edit.target)?.apply(edit)
    }

    fn finish(&mut self) -> Result<(), ReplayError> {
        let local = self.local.finish();
        local.and(self.remote.finish())
    }
}

fn catalogue_split_cells(
    cells: &[menu_checkpoint::transfer::block::ContentEntitySettlement],
) -> menu_checkpoint::transfer::block::MixedDestination<'_> {
    use menu_checkpoint::transfer::block::MixedDestination;
    if cells
        .iter()
        .all(|cell| cell.expected.entity.as_ref() == Some(&cell.replacement))
    {
        MixedDestination::GuardedEntities(cells)
    } else {
        MixedDestination::Entities(cells)
    }
}

fn commit_split_catalogue(
    (remote, remote_gate): (&World, &tokio::sync::MutexGuard<'_, ()>),
    (local, local_gate): WorldFence<'_, '_>,
    local_cells: menu_checkpoint::transfer::block::MixedDestination<'_>,
    remote_cells: menu_checkpoint::transfer::block::MixedDestination<'_>,
    mut transfer: Transfer,
) -> bool {
    use menu_checkpoint::transfer::block::with_fenced_destination;
    let Some(local_gate) = local_gate else {
        return false;
    };
    with_fenced_destination(
        local,
        local_gate,
        &[],
        local_cells,
        |server, local_dimension, _, _, here, local_storage| {
            with_fenced_destination(
                remote,
                remote_gate,
                &[],
                remote_cells,
                |_, remote_dimension, _, _, there, remote_storage| {
                    if local_dimension == remote_dimension {
                        return false;
                    }
                    transfer.edits.extend(here);
                    transfer.edits.extend(there);
                    commit_inventory_transfer(
                        &saved_data::world_save_path(remote),
                        &transfer,
                        remote,
                        server,
                        &mut SplitCatalogueStorage {
                            local_dimension,
                            remote_dimension,
                            local: local_storage,
                            remote: remote_storage,
                        },
                    )
                },
            )
            .is_some_and(|(paid, changes)| {
                debug_assert!(changes.is_empty());
                paid
            })
        },
    )
    .is_some_and(|(paid, changes)| {
        debug_assert!(changes.is_empty());
        paid
    })
}

pub(super) fn commit_catalogue_peer(
    world: &World,
    server: &pumpkin_core::server::Server,
    gate: &tokio::sync::MutexGuard<'_, ()>,
    destination: WorldFence<'_, '_>,
    target: crate::containers::MenuTarget<'_>,
    mut transfer: Transfer,
    publications: Vec<TransferEdit>,
) -> bool {
    use crate::containers::MenuTarget;
    use menu_checkpoint::transfer::block::{MixedDestination, with_fenced_destination};
    let split = match &target {
        MenuTarget::RelayedCatalogue { local, transit } => Some((
            MixedDestination::Entities(local),
            MixedDestination::GuardedEntities(transit),
        )),
        MenuTarget::LinkedBucketCohort { local, remote } => Some((
            MixedDestination::Entities(local),
            MixedDestination::Entities(remote),
        )),
        MenuTarget::LinkedItemPair { local, remote } => {
            Some((catalogue_split_cells(local), catalogue_split_cells(remote)))
        }
        MenuTarget::LinkedDeviceSplit { local, remote } => {
            // The v18 boundary requires exactly two unchanged cells on each side.
            let peer = if remote.len() == 2 {
                MixedDestination::GuardedEntities(remote)
            } else {
                MixedDestination::Entities(remote)
            };
            Some((MixedDestination::Entities(local), peer))
        }
        _ => None,
    };
    if let Some((local, remote)) = split {
        return publications.is_empty()
            && commit_split_catalogue((world, gate), destination, local, remote, transfer);
    }
    let path = saved_data::world_save_path(world);
    let player_data = menu_checkpoint::transfer::player::PlayerStorage(&server.player_data_storage);
    let local_guards = match &target {
        crate::containers::MenuTarget::LinkedDeviceCohort { local, .. }
        | crate::containers::MenuTarget::LinkedRegisteredBucket { local, .. } => Some(*local),
        _ => None,
    };
    let settle = || {
        crate::containers::settle_menu_transfer(
            world,
            server,
            gate,
            target,
            player_data,
            |cells, storage| {
                transfer.edits.extend(cells);
                transfer.edits.extend(publications);
                commit_inventory_transfer(&path, &transfer, world, server, storage)
            },
        )
    };
    let Some(local) = local_guards else {
        return settle();
    };
    let (destination, Some(gate)) = destination else {
        return false;
    };
    with_fenced_destination(
        destination,
        gate,
        &[],
        MixedDestination::GuardedEntities(local),
        |_, _, _, _, _, _| settle(),
    )
    .is_some_and(|(paid, changes)| {
        debug_assert!(changes.is_empty());
        paid
    })
}

fn replace_linked_paid_container(
    image: &Image,
    slot: Option<usize>,
    expected: &ItemStack,
    replacement: &ItemStack,
) -> Option<(Vec<Edit>, Vec<TransferEdit>, ItemStack)> {
    if let Some(slot) = slot {
        if !image.cursor.is_empty() || !same(image.slots.get(slot)?, expected) {
            return None;
        }
        Some((
            vec![Edit::new(slot, expected.clone(), replacement.clone())],
            Vec::new(),
            image.cursor.clone(),
        ))
    } else {
        same(&image.cursor, expected).then(|| (Vec::new(), Vec::new(), replacement.clone()))
    }
}

fn plan_menu_transfer(
    world: &World,
    player: &Player,
    image: &Image,
    moved: &ItemStack,
    player_end: &crate::containers::PlayerEnd,
) -> Option<(Vec<Edit>, Vec<TransferEdit>, ItemStack)> {
    use crate::containers::PlayerEnd;
    match player_end {
        PlayerEnd::Inventory | PlayerEnd::ExactInventory => {
            let overflow = matches!(player_end, PlayerEnd::Inventory);
            let (slots, publications) = plan_give(world, player, image, moved, overflow)?;
            Some((slots, publications, image.cursor.clone()))
        }
        PlayerEnd::PlayerBucket { carried } => {
            let (slots, publications) = plan_player_bucket(world, player, image, moved, *carried)?;
            Some((slots, publications, image.cursor.clone()))
        }
        PlayerEnd::LinkedBucketResult { quick, carried } => {
            let (slots, cursor) = plan_linked_bucket_result(image, moved, *quick, *carried)?;
            Some((slots, Vec::new(), cursor))
        }
        PlayerEnd::LinkedCarriedDeposit { slot, .. } => replace_linked_paid_container(
            image,
            *slot,
            moved,
            &ItemStack::new(1, &pumpkin_data::item::Item::BUCKET),
        ),
        PlayerEnd::LinkedFluidContainer {
            slot, replacement, ..
        } => replace_linked_paid_container(image, *slot, moved, replacement),
        PlayerEnd::Cursor => Some((
            Vec::new(),
            Vec::new(),
            native_cursor_credit(&image.cursor, moved)?,
        )),
        PlayerEnd::Result {
            into_inventory,
            remainders,
        } => {
            let cursor = if *into_inventory {
                image.cursor.clone()
            } else {
                native_cursor_credit(&image.cursor, moved)?
            };
            if remainders.is_empty() && !into_inventory {
                return Some((Vec::new(), Vec::new(), cursor));
            }
            let mut publications = Vec::new();
            let sources = remainders.iter().chain(into_inventory.then_some(moved));
            let slots = give_batch(image, sources, |source, count| {
                publications.push(player_drop(world, player, source.copy_with_count(count))?);
                Some(())
            })?;
            Some((slots, publications, cursor))
        }
        PlayerEnd::Deposit { slot, source } => {
            let remainder = match source.item_count.checked_sub(moved.item_count)? {
                0 => ItemStack::EMPTY.clone(),
                count => source.copy_with_count(count),
            };
            if let Some(slot) = slot {
                let edit = Edit::new(*slot, source.clone(), remainder);
                Some((vec![edit], Vec::new(), image.cursor.clone()))
            } else {
                same(&image.cursor, source).then_some((Vec::new(), Vec::new(), remainder))
            }
        }
    }
}

pub(super) fn plan_linked_bucket_result(
    image: &Image,
    output: &ItemStack,
    quick: bool,
    carried: bool,
) -> Option<(Vec<Edit>, ItemStack)> {
    if !image.cursor.is_empty() || output.item_count != 1 {
        return None;
    }
    let plain = ItemStack::new(1, &pumpkin_data::item::Item::BUCKET);
    let payer = (0..PlayerInventory::MAIN_SIZE)
        .chain(std::iter::once(PlayerInventory::OFF_HAND_SLOT))
        .find(|&slot| {
            image.slots.get(slot).is_some_and(|stack| {
                !stack.is_empty() && stack.are_items_and_components_equal(&plain)
            })
        });
    if payer.is_some() != carried {
        return None;
    }
    let Some(payer) = payer else {
        if !quick {
            return Some((Vec::new(), output.clone()));
        }
        let target = image.slots[..PlayerInventory::MAIN_SIZE]
            .iter()
            .position(ItemStack::is_empty)?;
        return Some((
            vec![Edit::new(target, ItemStack::EMPTY.clone(), output.clone())],
            image.cursor.clone(),
        ));
    };
    let expected = image.slots.get(payer)?;
    let remaining = expected.item_count.checked_sub(1)?;
    let remainder = if remaining == 0 {
        ItemStack::EMPTY.clone()
    } else {
        expected.copy_with_count(remaining)
    };
    if !quick {
        return Some((
            vec![Edit::new(payer, expected.clone(), remainder)],
            output.clone(),
        ));
    }
    // The one paid bucket frees its main slot before the first-empty search.
    // Never spill a Shift result or replace unrelated inventory on refusal.
    let target = image.slots[..PlayerInventory::MAIN_SIZE]
        .iter()
        .enumerate()
        .position(|(slot, stack)| stack.is_empty() || (slot == payer && remaining == 0))?;
    let edits = if target == payer {
        vec![Edit::new(payer, expected.clone(), output.clone())]
    } else {
        vec![
            Edit::new(payer, expected.clone(), remainder),
            Edit::new(target, image.slots[target].clone(), output.clone()),
        ]
    };
    Some((edits, ItemStack::EMPTY.clone()))
}

fn first_carried_bucket(image: &Image) -> Option<usize> {
    (0..PlayerInventory::MAIN_SIZE)
        .chain(std::iter::once(PlayerInventory::OFF_HAND_SLOT))
        .find(|&slot| {
            image.slots.get(slot).is_some_and(|stack| {
                !stack.is_empty() && stack.item == &pumpkin_data::item::Item::BUCKET
            })
        })
}

fn plan_player_bucket(
    world: &World,
    player: &Player,
    image: &Image,
    output: &ItemStack,
    carried: bool,
) -> Option<(Vec<Edit>, Vec<TransferEdit>)> {
    match (carried, first_carried_bucket(image)) {
        (false, None) => plan_give(world, player, image, output, true),
        (true, Some(slot)) => {
            // The same placement order as native Item.use, with the paid slot
            // already debited. Do not mutate the transaction's original image.
            let expected = &image.slots[slot];
            let mut trial = Image {
                player: image.player,
                revision: image.revision,
                selected: image.selected,
                slots: image.slots.clone(),
                cursor: image.cursor.clone(),
                paid_grid: image.paid_grid.clone(),
            };
            let (edits, remaining) =
                plan_ordinary_hand_exchange(&mut trial, slot, expected, output, false)?;
            let publications = if remaining == 0 {
                Vec::new()
            } else {
                vec![player_drop(
                    world,
                    player,
                    output.copy_with_count(remaining),
                )?]
            };
            Some((edits, publications))
        }
        _ => None,
    }
}

pub(super) fn withdrawal_worlds<const REMOTE: bool>(
    source: &World,
    player: &Player,
) -> Option<(
    std::sync::Arc<pumpkin_core::server::Server>,
    std::sync::Arc<World>,
    bool,
)> {
    if player.get_entity().is_removed() || saved_data::external_checkpoint().is_some() {
        return None;
    }
    let server = source.server.upgrade()?;
    let destination = player.world();
    let remote = !std::ptr::eq(source, destination.as_ref());
    if remote
        && (!REMOTE
            || source.level.level_folder.root_folder != destination.level.level_folder.root_folder
            || !std::sync::Arc::ptr_eq(&server, &destination.server.upgrade()?))
    {
        return None;
    }
    Some((server, destination, remote))
}

pub(super) fn native_cursor_credit(cursor: &ItemStack, credit: &ItemStack) -> Option<ItemStack> {
    if !cursor.is_empty() && !same(cursor, &credit.copy_with_count(cursor.item_count)) {
        return None;
    }
    let count = cursor.item_count.checked_add(credit.item_count)?;
    (count <= credit.get_max_stack_size()).then(|| credit.copy_with_count(count))
}
