//! Ordinary and legacy guarded player hand exchanges.

#[cfg(test)]
use super::Uuid;
use super::{
    Edit, Image, ItemStack, Player, PlayerInventory, Str, World, give_split, parse_stack,
    player_drop, prepare, same, saved_data, spawn_from_player, sync_slot_edits,
};

fn plan_hand_exchange(
    image: &Image,
    slot: usize,
    expected: &ItemStack,
    output: &ItemStack,
    creative: bool,
) -> Option<(Vec<Edit>, u8)> {
    if expected.is_empty() || !same(image.slots.get(slot)?, expected) {
        return None;
    }
    let (mut edits, remainder) = give_split(image, output)?;
    let replacement = |stack: &ItemStack| {
        if creative {
            stack.clone()
        } else {
            stack.copy_with_count(stack.item_count - 1)
        }
    };
    if let Some(hand) = edits.iter_mut().find(|edit| edit.slot == slot) {
        hand.replacement = replacement(&hand.replacement);
    } else {
        edits.push(Edit {
            slot,
            expected: expected.clone(),
            replacement: replacement(expected),
        });
    }
    Some((edits, remainder))
}

/// Ordinary Item.use exchanges debit before insertion, so a consumed final
/// input can release an inventory slot even when every other slot is full.
pub(super) fn plan_ordinary_hand_exchange(
    image: &mut Image,
    slot: usize,
    expected: &ItemStack,
    output: &ItemStack,
    retain_input: bool,
) -> Option<(Vec<Edit>, u8)> {
    if retain_input {
        return plan_hand_exchange(image, slot, expected, output, true);
    }
    if expected.is_empty() || !same(image.slots.get(slot)?, expected) {
        return None;
    }
    image.slots[slot] = expected.copy_with_count(expected.item_count - 1);
    let (mut edits, remaining) = give_split(image, output)?;
    if let Some(hand) = edits.iter_mut().find(|edit| edit.slot == slot) {
        hand.expected = expected.clone();
    } else {
        edits.push(Edit {
            slot,
            expected: expected.clone(),
            replacement: image.slots[slot].clone(),
        });
    }
    Some((edits, remaining))
}

/// # Safety
/// Both stack descriptors must remain valid for this call.
pub unsafe fn exchange_hand(
    world: &World,
    player: &Player,
    hand: pumpkin_util::Hand,
    expected: Str,
    output: Str,
) -> bool {
    // SAFETY: the caller lends both saved stack descriptors.
    unsafe { exchange_hand_with(world, player, hand, expected, output, false, false) }
}

/// # Safety
/// Both stack descriptors must remain valid for this call.
pub unsafe fn exchange_ordinary_hand(
    world: &World,
    player: &Player,
    hand: pumpkin_util::Hand,
    expected: Str,
    output: Str,
    consume_creative: bool,
) -> bool {
    // SAFETY: the caller lends both saved stack descriptors.
    unsafe {
        exchange_hand_with(
            world,
            player,
            hand,
            expected,
            output,
            consume_creative,
            true,
        )
    }
}

unsafe fn exchange_hand_with(
    world: &World,
    player: &Player,
    hand: pumpkin_util::Hand,
    expected: Str,
    output: Str,
    consume_creative: bool,
    debit_first: bool,
) -> bool {
    if crate::interaction::has_staged_hand_use(player)
        || saved_data::external_checkpoint().is_some()
    {
        return false;
    }
    let (Some(expected), Some(output), Some(server)) = (
        parse_stack(expected),
        parse_stack(output),
        world.server.upgrade(),
    ) else {
        return false;
    };
    let creative = player.is_creative() && !consume_creative;
    let plan = server
        .player_data_storage
        .with_transfer_save(player, |save| {
            let mut image = Image::from_nbt(player.gameprofile.id, &save.nbt)?;
            let slot = if hand == pumpkin_util::Hand::Right {
                usize::from(image.selected)
            } else {
                PlayerInventory::OFF_HAND_SLOT
            };
            let (edits, remaining) = if debit_first {
                plan_ordinary_hand_exchange(&mut image, slot, &expected, &output, creative)?
            } else {
                plan_hand_exchange(&image, slot, &expected, &output, creative)?
            };
            Some((edits, remaining, slot))
        });
    let Some((edits, remaining, slot)) = plan else {
        return false;
    };
    let selected = (hand == pumpkin_util::Hand::Right).then_some(slot);
    if remaining > 0 && !creative {
        return player_drop(world, player, output.copy_with_count(remaining)).is_some_and(|drop| {
            spawn_from_player(world, player, &edits, || Some(vec![drop]), None, selected).is_some()
        });
    }
    let Some(prepared) = prepare(player.inventory(), &edits) else {
        return false;
    };
    if selected.is_some_and(|slot| usize::from(prepared.inventory.get_selected_slot()) != slot) {
        return false;
    }
    prepared.commit(&edits);
    sync_slot_edits(player, edits);
    if remaining > 0 {
        player.drop_item(output.copy_with_count(remaining));
    }
    true
}

#[test]
fn ordinary_exchange_debits_before_insertion_and_preserves_exact_preimages()
-> Result<(), &'static str> {
    use pumpkin_data::item::Item;

    let bottle = ItemStack::new(1, &Item::GLASS_BOTTLE);
    let output = ItemStack::new(1, &Item::DIAMOND);
    let mut image = Image {
        player: Uuid::nil(),
        revision: 0,
        selected: 5,
        slots: vec![ItemStack::new(64, &Item::STONE); 41],
        cursor: ItemStack::EMPTY.clone(),
        paid_grid: Vec::new(),
    };
    image.slots[5] = bottle.clone();
    assert!(plan_ordinary_hand_exchange(&mut image, 4, &bottle, &output, false).is_none());
    let (edits, remaining) = plan_ordinary_hand_exchange(&mut image, 5, &bottle, &output, false)
        .ok_or("expected final input to release a slot")?;
    assert_eq!(remaining, 0);
    assert_eq!(edits.len(), 1);
    assert_eq!(edits[0].slot, 5);
    assert!(same(&edits[0].expected, &bottle));
    assert!(same(&edits[0].replacement, &output));

    let bottles = ItemStack::new(2, &Item::GLASS_BOTTLE);
    image.slots[5] = bottles.clone();
    let (edits, remaining) = plan_ordinary_hand_exchange(&mut image, 5, &bottles, &output, false)
        .ok_or("expected overflow plan")?;
    assert_eq!(remaining, 1);
    assert_eq!(edits.len(), 1);
    assert!(same(&edits[0].expected, &bottles));
    assert!(same(&edits[0].replacement, &bottle));
    image.slots[5] = bottles.clone();
    let (edits, remaining) = plan_ordinary_hand_exchange(&mut image, 5, &bottles, &output, true)
        .ok_or("expected creative retention plan")?;
    assert_eq!(remaining, 1);
    assert!(same(&edits[0].replacement, &bottles));
    Ok(())
}
