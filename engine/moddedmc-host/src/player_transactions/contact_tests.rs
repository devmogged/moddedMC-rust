use super::*;
use pumpkin_data::item::Item;

#[test]
fn creative_overwrite_only_admits_occupied_ordinary_default_native_cells() {
    use pumpkin_data::Block;

    let stone = Block::STONE.default_state.id;
    let andesite = Block::ANDESITE.default_state.id;
    let request = |before: BlockStateId, after: BlockStateId| abi::PlainPlayerPlacement {
        position: abi::Pos::default(),
        before: before.as_u32(),
        after: after.as_u32(),
        face: 1,
        payment: std::ptr::null(),
        guard: std::ptr::null(),
    };
    assert_eq!(creative_overwrite_states(&request(stone, andesite)), Some((stone, andesite)));
    assert!(creative_overwrite_states(&request(stone, stone)).is_none());
    for block in [
        &Block::AIR,
        &Block::BEDROCK,
        &Block::WATER,
        &Block::CHEST,
        &Block::STONE_SLAB,
    ] {
        let state = block.default_state.id;
        assert!(creative_overwrite_states(&request(state, andesite)).is_none());
        assert!(creative_overwrite_states(&request(stone, state)).is_none());
    }
    assert!(Block::OAK_LOG.states.len() > 1);
    for state in Block::OAK_LOG.states {
        assert!(creative_overwrite_states(&request(state.id, andesite)).is_none());
        assert!(creative_overwrite_states(&request(stone, state.id)).is_none());
    }
}

fn stack(count: u8) -> ItemStack {
    ItemStack::new(count, &Item::DIAMOND)
}

#[test]
fn menu_journal_compares_both_preimages_and_advances_one_revision() {
    let mut image = Image {
        player: Uuid::new_v4(),
        selected: 1,
        revision: 11,
        cursor: stack(3),
        slots: vec![ItemStack::EMPTY.clone(); 41],
        paid_grid: Vec::new(),
    };
    image.slots[1] = stack(5);
    let slots = [Edit::new(1, stack(5), stack(4))];
    let cursor = Some((&stack(3), &stack(4)));
    assert!(player_slot_images(&mut image, &slots, Some((&stack(2), &stack(4)))).is_none());
    assert!(player_slot_images(&mut image, &[Edit::new(1, stack(6), stack(4))], cursor).is_none());
    let (before, after) = player_slot_images(&mut image, &slots, cursor).unwrap();
    let before = Image::decode(image.player, &before).unwrap();
    let after = Image::decode(image.player, &after).unwrap();
    assert_eq!(
        (
            before.revision,
            before.cursor.item_count,
            before.slots[1].item_count
        ),
        (11, 3, 5)
    );
    assert_eq!(
        (
            after.revision,
            after.cursor.item_count,
            after.slots[1].item_count
        ),
        (12, 4, 4)
    );
}

#[test]
fn result_batch_coalesces_shared_slots_and_spills_only_the_unpaid_remainder() {
    let mut image = Image {
        player: Uuid::new_v4(),
        selected: 1,
        revision: 0,
        cursor: ItemStack::EMPTY.clone(),
        slots: vec![ItemStack::new(64, &Item::PAPER); 41],
        paid_grid: Vec::new(),
    };
    image.slots[1] = stack(61);
    image.slots[PlayerInventory::OFF_HAND_SLOT] = stack(63);
    let inputs = [stack(2), stack(4)];
    let mut excess = Vec::new();
    let edits = give_batch(&image, &inputs, |_, count| {
        excess.push(count);
        Some(())
    })
    .unwrap();
    assert_eq!(excess, [2]);
    assert_eq!(edits.len(), 2);
    assert_eq!(edits[0].slot, 1);
    assert_eq!(edits[0].expected.item_count, 61);
    assert_eq!(edits[0].replacement.item_count, 64);
    assert_eq!(edits[1].slot, PlayerInventory::OFF_HAND_SLOT);
    assert_eq!(edits[1].replacement.item_count, 64);
    assert!(give_batch(&image, &inputs, |_, _| None).is_none());
    assert_eq!(image.slots[1].item_count, 61);
    assert!(native_cursor_credit(&stack(61), &stack(4)).is_none());
    assert!(native_cursor_credit(&image.slots[0], &stack(1)).is_none());
}

#[test]
fn linked_bucket_requires_room_after_payment_and_keeps_the_other_hand() {
    let plain = |count| ItemStack::new(count, &Item::BUCKET);
    let filled = ItemStack::new(1, &Item::WATER_BUCKET);
    let offhand = PlayerInventory::OFF_HAND_SLOT;
    let mut image = Image {
        player: Uuid::new_v4(),
        selected: 0,
        revision: 0,
        cursor: ItemStack::EMPTY.clone(),
        slots: vec![stack(1); 41],
        paid_grid: Vec::new(),
    };
    image.slots[1] = plain(2);
    image.slots[offhand] = plain(1);

    assert!(plan_linked_bucket_result(&image, &filled, true, true).is_none());
    let (edits, cursor) = plan_linked_bucket_result(&image, &filled, false, true).unwrap();
    assert_eq!(edits.len(), 1);
    let paid = &edits[0];
    assert_eq!(paid.slot, 1);
    assert_eq!(paid.expected.item_count, 2);
    assert_eq!(paid.replacement.item_count, 1);
    assert!(same(&cursor, &filled));

    image.slots[1] = plain(1);
    let (edits, cursor) = plan_linked_bucket_result(&image, &filled, true, true).unwrap();
    assert_eq!(edits.len(), 1);
    let paid_and_replaced = &edits[0];
    assert_eq!(paid_and_replaced.slot, 1);
    assert!(same(&paid_and_replaced.replacement, &filled));
    assert!(cursor.is_empty());

    image.slots[1] = stack(1);
    image.slots[17] = ItemStack::EMPTY.clone();
    let (edits, cursor) = plan_linked_bucket_result(&image, &filled, true, true).unwrap();
    assert_eq!(
        edits.iter().map(|edit| edit.slot).collect::<Vec<_>>(),
        [offhand, 17]
    );
    assert!(edits[0].replacement.is_empty());
    assert!(same(&edits[1].replacement, &filled));
    assert!(cursor.is_empty());
    image.cursor = stack(1);
    assert!(plan_linked_bucket_result(&image, &filled, false, true).is_none());
}

#[test]
fn linked_network_bucket_never_displaces_carried_payment_or_spills() {
    let filled = ItemStack::new(1, &Item::WATER_BUCKET);
    let empty = ItemStack::new(1, &Item::BUCKET);
    let offhand = PlayerInventory::OFF_HAND_SLOT;
    let mut image = Image {
        player: Uuid::new_v4(),
        selected: 0,
        revision: 0,
        cursor: ItemStack::EMPTY.clone(),
        slots: vec![stack(1); 41],
        paid_grid: Vec::new(),
    };
    assert!(plan_linked_bucket_result(&image, &filled, true, false).is_none());
    let (edits, cursor) = plan_linked_bucket_result(&image, &filled, false, false).unwrap();
    assert!(edits.is_empty());
    assert!(same(&cursor, &filled));

    image.slots[7] = ItemStack::EMPTY.clone();
    let (edits, cursor) = plan_linked_bucket_result(&image, &filled, true, false).unwrap();
    assert_eq!(edits.len(), 1);
    assert_eq!(edits[0].slot, 7);
    assert!(edits[0].expected.is_empty());
    assert!(same(&edits[0].replacement, &filled));
    assert!(cursor.is_empty());

    image.slots[offhand] = empty;
    assert!(plan_linked_bucket_result(&image, &filled, true, false).is_none());
    assert!(plan_linked_bucket_result(&image, &filled, false, false).is_none());
    assert!(plan_linked_bucket_result(&image, &filled, false, true).is_some());
    image.slots[offhand] = ItemStack::EMPTY.clone();
    image.cursor = stack(1);
    assert!(plan_linked_bucket_result(&image, &filled, false, false).is_none());
}

#[test]
fn transfer_device_cannot_overwrite_delivery_or_change_stack_identity() {
    let mut slots = vec![Edit::new(2, stack(1), stack(5))];
    assert!(append_device(&mut slots, Edit::new(2, stack(1), stack(1))).is_none());
    assert!(append_device(&mut slots, Edit::new(3, stack(2), stack(1))).is_none());
    let other = ItemStack::new(1, &Item::EMERALD);
    assert!(append_device(&mut slots, Edit::new(3, stack(1), other)).is_none());
    assert!(append_device(&mut slots, Edit::new(3, stack(1), stack(1))).is_some());
    assert_eq!(slots.len(), 2);
}

#[test]
fn contact_debit_keeps_exact_never_pickup_record_and_rejects_stale_input() {
    let id = Uuid::new_v4();
    let before = stack(5);
    let mut record = NbtCompound::new();
    record.put_uuid("UUID", id);
    record.put_string("id", "minecraft:item".to_owned());
    record.put_short("PickupDelay", i16::MAX);
    record.put_int("Age", 37);
    record.put_compound("Item", before.to_nbt().unwrap());
    assert!(debit_record(&record, id, &before, &stack(2), false).is_err());
    assert!(debit_record(&record, id, &before, &stack(2), true).is_err());
    let debit = |expected: &ItemStack, remaining: &ItemStack| {
        debit_record_with_policy(&record, id, expected, remaining, PickupDelayPolicy::Contact)
    };
    let mut expected = record.clone();
    expected.put_compound("Item", stack(2).to_nbt().unwrap());
    assert_eq!(debit(&before, &stack(2)), Ok(Some(expected)));
    assert_eq!(debit(&before, ItemStack::EMPTY), Ok(None));
    assert!(debit(&stack(4), &stack(2)).is_err());
    assert!(debit(&before, &stack(6)).is_err());
    assert!(
        debit_record_with_policy(
            &record,
            Uuid::new_v4(),
            &before,
            &stack(2),
            PickupDelayPolicy::Contact,
        )
        .is_err()
    );
    record.child_tags.remove("PickupDelay");
    assert!(
        debit_record_with_policy(&record, id, &before, &stack(2), PickupDelayPolicy::Contact,)
            .is_err()
    );
}
