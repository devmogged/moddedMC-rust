//! Guarded armor stand chest-equipment settlement.

use super::{
    Edit, EntityBase, EntityEquipment, Image, ItemStack, NbtCompound, Player, PlayerInventory, Str,
    Target, Transfer, TransferEdit, Uuid, World, actor_entity_edit, commit_actor_decision,
    direct_player_checkpoint, entity, prepare, same, saved_data,
};

fn stand_chest_preimage(raw: Str) -> Option<ItemStack> {
    if raw.len == 0 {
        Some(ItemStack::EMPTY.clone())
    } else {
        crate::stacks::read_exact_stack(raw)
            .filter(|stack| !stack.is_empty() && stack.item_count == 1)
    }
}

/// Require the entire flushed native equipment compound to agree with the
/// locked live equipment. Then alter only the selected physical chest field.
fn stand_chest_record_after(
    record: &NbtCompound,
    equipment: &EntityEquipment,
    expected: &ItemStack,
    replacement: &ItemStack,
) -> Option<NbtCompound> {
    use pumpkin_data::data_component_impl::EquipmentSlot;
    if record.get_string("id") != Some("minecraft:armor_stand")
        || !same(&equipment.get(&EquipmentSlot::CHEST), expected)
    {
        return None;
    }
    let mut current = NbtCompound::new();
    for (slot, stack) in &equipment.equipment {
        if let Some(stack) = stack.to_nbt() {
            current.put_compound(slot.to_name(), stack);
        }
    }
    let saved = record.get_compound("equipment");
    if (record.get("equipment").is_some() && saved.is_none())
        || saved.map_or(!current.child_tags.is_empty(), |saved| *saved != current)
    {
        return None;
    }
    let chest = EquipmentSlot::CHEST.to_name();
    if let Some(stack) = replacement.to_nbt() {
        current.put_compound(chest, stack);
    } else {
        current.child_tags.remove(chest.as_ref());
    }
    let mut after = record.clone();
    if current.child_tags.is_empty() {
        after.child_tags.remove("equipment");
    } else {
        after.put_compound("equipment", current);
    }
    Some(after)
}

fn stand_chest_exchange_live(
    world: &World,
    player: &Player,
    stand: &pumpkin_core::entity::decoration::armor_stand::ArmorStandEntity,
    hand: crate::interaction::TransactionHand,
) -> bool {
    use pumpkin_data::entity::EntityPose;
    let actor = stand.get_entity();
    !player.is_spectator()
        && player.get_entity().is_alive()
        && !player.get_entity().is_removed()
        && player.get_entity().pose.load() != EntityPose::Crouching
        && std::ptr::eq(world, player.world().as_ref())
        && std::ptr::eq(world, actor.world.load().as_ref())
        && actor.is_alive()
        && !actor.is_removed()
        && !stand.is_marker()
        && !actor.has_vehicle()
        && !actor.has_passengers()
        && PlayerInventory::is_valid_hotbar_index(hand.slot)
        && hand.matches(player, hand.slot, ItemStack::EMPTY)
}

/// Exact registered-owner chest exchange. The actual hand frame and player
/// selection are checked again inside the same save fence. The two inverse
/// physical afterimages are derived here, not supplied by mod code.
pub fn armor_stand_chest_swap(
    world: &World,
    player: &Player,
    stand: &pumpkin_core::entity::decoration::armor_stand::ArmorStandEntity,
    owner: usize,
    hand: crate::interaction::TransactionHand,
    expected_player: Str,
    expected_stand: Str,
) -> bool {
    use pumpkin_data::data_component_impl::EquipmentSlot;
    let (Some(wearer), Some(other), Some(server), Some(living)) = (
        stand_chest_preimage(expected_player),
        stand_chest_preimage(expected_stand),
        world.server.upgrade(),
        stand.get_living_entity(),
    ) else {
        return false;
    };
    if same(&wearer, &other)
        || ![&wearer, &other].iter().any(|stack| {
            !stack.is_empty() && crate::content::owns_content_item(owner, stack.item.id)
        })
        || saved_data::external_checkpoint().is_some()
    {
        return false;
    }
    let actor = stand.get_entity();
    let result = server
        .player_data_storage
        .with_transfer_save(player, |save| {
            let gate = world.try_entity_checkpoint()?;
            let _mutation = actor.try_checkpoint_mutation()?;
            if !stand_chest_exchange_live(world, player, stand, hand) {
                return None;
            }
            let (mut storage, record) = entity::checkpoint_root(&server, world, &gate, actor)?;
            let chest = player
                .inventory()
                .equipment_slot_index(&EquipmentSlot::CHEST)?;
            let edits = [
                Edit {
                    slot: chest,
                    expected: wearer.clone(),
                    replacement: other.clone(),
                },
                Edit {
                    slot: hand.slot,
                    expected: ItemStack::EMPTY.clone(),
                    replacement: ItemStack::EMPTY.clone(),
                },
                Edit {
                    slot: PlayerInventory::OFF_HAND_SLOT,
                    expected: ItemStack::EMPTY.clone(),
                    replacement: ItemStack::EMPTY.clone(),
                },
            ];
            let prepared = prepare(player.inventory(), &edits)?;
            // Hold the native stand gear across the decision: ordinary stand
            // equipment clicks also take this same lock.
            let mut gear = living.entity_equipment.try_lock().ok()?;
            let after_record = stand_chest_record_after(&record, &gear, &other, &wearer)?;
            let path = saved_data::world_save_path(world);
            let root = &world.level.level_folder.root_folder;
            if server.player_data_storage.save_root()? != root {
                return None;
            }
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
            let transfer = Transfer {
                id: Uuid::new_v4(),
                edits: vec![
                    actor_entity_edit(&storage.dimension, &record, &after_record)?,
                    TransferEdit {
                        target: Target::Player(checkpoint.player),
                        before: Some(checkpoint.before),
                        after: Some(checkpoint.after),
                    },
                ],
            };
            commit_actor_decision(&path, &transfer, &mut storage)?;
            // Publication is only after one durable decision. Both live
            // afterimages are the exact inverse of their verified preimages.
            gear.put(&EquipmentSlot::CHEST, wearer.clone());
            drop(gear);
            prepared.commit(&edits);
            player.menu_checkpoint.store(metadata);
            hand.mirror(hand.slot, ItemStack::EMPTY);
            Some(chest)
        });
    let Some(chest) = result else {
        return false;
    };
    living.send_equipment_changes(&[(EquipmentSlot::CHEST, wearer)]);
    player.sync_hand_slot(chest, other);
    true
}

#[test]
fn stand_chest_record_replaces_only_exact_native_equipment() -> Result<(), &'static str> {
    use pumpkin_data::{data_component_impl::EquipmentSlot, item::Item};
    let mut gear = EntityEquipment::new();
    let old = ItemStack::new(1, &Item::IRON_CHESTPLATE);
    let next = ItemStack::new(1, &Item::DIAMOND_CHESTPLATE);
    let boots = ItemStack::new(1, &Item::IRON_BOOTS);
    gear.put(&EquipmentSlot::CHEST, old.clone());
    gear.put(&EquipmentSlot::FEET, boots.clone());
    let mut record = NbtCompound::new();
    record.put_string("id", "minecraft:armor_stand".to_owned());
    record.put_int("DisabledSlots", 31);
    let mut equipped = NbtCompound::new();
    equipped.put_compound(
        EquipmentSlot::CHEST.to_name(),
        old.to_nbt().ok_or("old chest image")?,
    );
    equipped.put_compound(
        EquipmentSlot::FEET.to_name(),
        boots.to_nbt().ok_or("old boots image")?,
    );
    record.put_compound("equipment", equipped);
    let after =
        stand_chest_record_after(&record, &gear, &old, &next).ok_or("exact stand replacement")?;
    assert_eq!(after.get_int("DisabledSlots"), Some(31));
    let equipped = after
        .get_compound("equipment")
        .ok_or("stand equipment image")?;
    assert_eq!(
        equipped.get_compound(EquipmentSlot::CHEST.to_name()),
        next.to_nbt().as_ref()
    );
    assert_eq!(
        equipped.get_compound(EquipmentSlot::FEET.to_name()),
        boots.to_nbt().as_ref()
    );
    assert!(stand_chest_record_after(&record, &gear, &next, &old).is_none());
    gear.put(&EquipmentSlot::FEET, ItemStack::EMPTY.clone());
    assert!(stand_chest_record_after(&record, &gear, &old, &next).is_none());
    Ok(())
}
