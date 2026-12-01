//! Guarded player inventory edits with an optional custom entity participant.
use std::sync::{MutexGuard, RwLockWriteGuard};

use moddedmc_api::abi::{self, EntityRef, Str, WorldRef};
use pumpkin_core::entity::EntityBase;
use pumpkin_data::{BlockStateId, data_component_impl::EquippableImpl, item_stack::ItemStack};
use pumpkin_inventory::{
    entity_equipment::EntityEquipment, player::player_inventory::PlayerInventory,
};

pub static TRANSACTIONS: abi::PlayerItemTransactionV1 = abi::PlayerItemTransactionV1 {
    size: size_of::<abi::PlayerItemTransactionV1>(),
    compare,
    compare_equipped,
};

pub static ATOMIC_GIVE: abi::AtomicGiveV1 = abi::AtomicGiveV1 {
    size: size_of::<abi::AtomicGiveV1>(),
    give: atomic_give,
};

struct Edit {
    slot: usize,
    expected: ItemStack,
    replacement: ItemStack,
}

fn parse_stack(data: Str) -> Option<ItemStack> {
    if data.len == 0 {
        return Some(ItemStack::EMPTY.clone());
    }
    if data.ptr.is_null() {
        return None;
    }
    let stack = crate::stacks::read_stack(data)?;
    (!stack.is_empty()).then_some(stack)
}

fn parse_edits(edits: &[abi::PlayerSlotEdit], armor: bool) -> Option<Vec<Edit>> {
    let mut used = 0u64;
    let mut result = Vec::with_capacity(edits.len());
    for edit in edits {
        let slot = usize::try_from(edit.slot).ok()?;
        if !(slot < PlayerInventory::MAIN_SIZE
            || slot == PlayerInventory::OFF_HAND_SLOT
            || (armor && (36..=39).contains(&slot)))
            || used & (1 << slot) != 0
        {
            return None;
        }
        used |= 1 << slot;
        let expected = parse_stack(edit.expected)?;
        let replacement = parse_stack(edit.replacement)?;
        if !replacement.is_empty() && replacement.item_count > replacement.get_max_stack_size() {
            return None;
        }
        result.push(Edit {
            slot,
            expected,
            replacement,
        });
    }
    Some(result)
}

fn same(a: &ItemStack, b: &ItemStack) -> bool {
    (a.is_empty() && b.is_empty()) || a.are_equal(b)
}

/// Match native occupied-slot priority (selected, offhand, then main),
/// followed by empty main slots. Work on a private copy until all items fit.
fn give_trial(
    main: &mut [ItemStack; PlayerInventory::MAIN_SIZE],
    offhand: &mut ItemStack,
    selected: usize,
    source: &ItemStack,
) -> bool {
    let max = source.get_max_stack_size();
    if source.is_empty() || max == 0 || selected >= 9 {
        return false;
    }
    let mut remaining = source.item_count;
    let merge = |slot: &mut ItemStack, remaining: &mut u8| {
        if !slot.is_empty() && slot.is_stackable() && slot.are_items_and_components_equal(source) {
            let amount =
                (*remaining).min(slot.get_max_stack_size().saturating_sub(slot.item_count));
            slot.increment(amount);
            *remaining -= amount;
        }
    };
    merge(&mut main[selected], &mut remaining);
    merge(offhand, &mut remaining);
    for (index, slot) in main.iter_mut().enumerate() {
        if index != selected {
            merge(slot, &mut remaining);
        }
    }
    for slot in main.iter_mut().filter(|slot| slot.is_empty()) {
        if remaining == 0 {
            break;
        }
        let amount = remaining.min(max);
        *slot = source.copy_with_count(amount);
        remaining -= amount;
    }
    remaining == 0
}

fn give_inventory(
    inventory: &PlayerInventory,
    source: &ItemStack,
) -> Option<Vec<(usize, ItemStack)>> {
    // Same lock order as prepare(); never wait while in another host callback.
    let mut equipment = inventory.entity_equipment.try_lock().ok()?;
    let mut main = inventory.main_inventory.try_write().ok()?;
    let offhand_slot = inventory
        .equipment_slots
        .get(&PlayerInventory::OFF_HAND_SLOT)?;
    let mut trial_main = main.clone();
    let mut trial_offhand = equipment.get(offhand_slot);
    if !give_trial(
        &mut trial_main,
        &mut trial_offhand,
        usize::from(inventory.get_selected_slot()),
        source,
    ) {
        return None;
    }
    let mut changed = Vec::new();
    for (index, (slot, replacement)) in main.iter_mut().zip(trial_main).enumerate() {
        if !same(slot, &replacement) {
            *slot = replacement.clone();
            changed.push((index, replacement));
        }
    }
    if !same(&equipment.get(offhand_slot), &trial_offhand) {
        equipment.put(offhand_slot, trial_offhand.clone());
        changed.push((PlayerInventory::OFF_HAND_SLOT, trial_offhand));
    }
    Some(changed)
}

unsafe extern "C" fn atomic_give(raw: WorldRef, player: EntityRef, source: Str) -> bool {
    if source.len == 0 || source.ptr.is_null() {
        return false;
    }
    // SAFETY: both handles are borrowed for this call.
    let (Some(world), Some(player)) = (
        unsafe { crate::content::world(raw) },
        unsafe { crate::content::entity(player) }.and_then(EntityBase::get_player),
    ) else {
        return false;
    };
    if !std::ptr::eq(world, player.world().as_ref())
        || crate::interaction::has_staged_hand_use(player)
    {
        return false;
    }
    let Some(stack) = crate::stacks::read_stack(source) else {
        return false;
    };
    let Some(changed) = give_inventory(player.inventory(), &stack) else {
        return false;
    };
    for (slot, stack) in changed {
        player.sync_hand_slot(slot, stack);
    }
    true
}

struct Prepared<'a> {
    equipment: MutexGuard<'a, EntityEquipment>,
    main: RwLockWriteGuard<'a, [ItemStack; PlayerInventory::MAIN_SIZE]>,
    inventory: &'a PlayerInventory,
}

fn prepare<'a>(inventory: &'a PlayerInventory, edits: &[Edit]) -> Option<Prepared<'a>> {
    // Never wait for player inventory while the world/entity locks are held.
    // Take equipment before main inventory, like PlayerInventory::swap_item.
    let equipment = inventory.entity_equipment.try_lock().ok()?;
    let main = inventory.main_inventory.try_write().ok()?;
    for edit in edits {
        if edit.slot >= PlayerInventory::MAIN_SIZE {
            let slot = inventory.equipment_slots.get(&edit.slot)?;
            if !same(&equipment.get(slot), &edit.expected) {
                return None;
            }
            if edit.slot != PlayerInventory::OFF_HAND_SLOT
                && !edit.replacement.is_empty()
                && !same(&edit.expected, &edit.replacement)
                && (edit.replacement.item_count != 1
                    || !edit
                        .replacement
                        .get_data_component::<EquippableImpl>()
                        .is_some_and(|eq| {
                            std::mem::discriminant(eq.slot) == std::mem::discriminant(slot)
                                && eq.allowed_entities.as_ref().is_none_or(|allowed| {
                                    allowed.contains(&pumpkin_data::entity::EntityType::PLAYER)
                                })
                        }))
            {
                return None;
            }
        } else if !same(&main[edit.slot], &edit.expected) {
            return None;
        }
    }
    Some(Prepared {
        equipment,
        main,
        inventory,
    })
}

impl Prepared<'_> {
    // All indices, counts, preimages and equipment mappings are validated.
    // No fallible work after the block entity commits.
    fn commit(mut self, edits: &[Edit]) {
        for edit in edits {
            if edit.slot >= PlayerInventory::MAIN_SIZE {
                self.equipment.put(
                    &self.inventory.equipment_slots[&edit.slot],
                    edit.replacement.clone(),
                );
            } else {
                self.main[edit.slot] = edit.replacement.clone();
            }
        }
    }
}

unsafe extern "C" fn compare(
    raw: WorldRef,
    player: EntityRef,
    slots: *const abi::PlayerSlotEdit,
    count: usize,
    entity: *const abi::ContentEntityEdit,
) -> bool {
    compare_impl(raw, player, slots, count, entity, false)
}

unsafe extern "C" fn compare_equipped(
    raw: WorldRef,
    player: EntityRef,
    slots: *const abi::PlayerSlotEdit,
    count: usize,
    entity: *const abi::ContentEntityEdit,
) -> bool {
    compare_impl(raw, player, slots, count, entity, true)
}

fn compare_impl(
    raw: WorldRef,
    player: EntityRef,
    slots: *const abi::PlayerSlotEdit,
    count: usize,
    entity: *const abi::ContentEntityEdit,
    armor: bool,
) -> bool {
    if !(1..=if armor { 41 } else { 37 }).contains(&count) || slots.is_null() {
        return false;
    }
    // SAFETY: handles and array are borrowed by the caller for this call.
    let (Some(world), Some(player)) = (
        unsafe { crate::content::world(raw) },
        unsafe { crate::content::entity(player) }.and_then(EntityBase::get_player),
    ) else {
        return false;
    };
    if !std::ptr::eq(world, player.world().as_ref())
        || crate::interaction::has_staged_hand_use(player)
    {
        return false;
    }
    // SAFETY: the caller borrows count entries for this call.
    let Some(edits) = parse_edits(unsafe { std::slice::from_raw_parts(slots, count) }, armor)
    else {
        return false;
    };
    let prepare_player = || prepare(player.inventory(), &edits);
    // SAFETY: a non-null optional participant is borrowed for this call.
    let prepared = if let Some(entity) = unsafe { entity.as_ref() } {
        if entity.expected.len > abi::MAX_BLOCK_ENTITY_BYTES
            || entity.replacement.len > abi::MAX_BLOCK_ENTITY_BYTES
            || entity.expected.ptr.is_null()
            || entity.replacement.ptr.is_null()
        {
            return false;
        }
        // SAFETY: both NBT byte slices are borrowed for this call.
        let (Some(state), Some(expected), Some(replacement)) = (
            BlockStateId::from_runtime_id(entity.state),
            crate::content::read_nbt(unsafe { entity.expected.bytes() }),
            crate::content::read_nbt(unsafe { entity.replacement.bytes() }),
        ) else {
            return false;
        };
        world.compare_content_entity_with(
            &crate::content::block_pos(entity.position),
            state,
            entity.incarnation,
            &expected,
            &replacement,
            prepare_player,
        )
    } else {
        prepare_player()
    };
    let Some(prepared) = prepared else {
        return false;
    };
    prepared.commit(&edits);
    // Both participants are now committed; release inventory locks before client updates.
    for edit in edits {
        if !same(&edit.expected, &edit.replacement) {
            player.sync_hand_slot(edit.slot, edit.replacement);
        }
    }
    true
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use pumpkin_data::item::Item;
    use pumpkin_nbt::Nbt;
    use std::sync::{Arc, Mutex};

    fn stack(count: u8) -> ItemStack {
        ItemStack::new(count, &Item::DIAMOND)
    }

    fn saved(stack: &ItemStack) -> Vec<u8> {
        stack
            .to_nbt()
            .map_or_else(Vec::new, |nbt| Nbt::from(nbt).write_canonical().to_vec())
    }

    fn inventory() -> PlayerInventory {
        PlayerInventory::new(
            Arc::new(Mutex::new(EntityEquipment::new())),
            Arc::new(pumpkin_inventory::build_equipment_slots()),
        )
    }

    #[test]
    fn atomic_give_does_not_commit_a_partial_insert() {
        let inv = inventory();
        let mut main = inv.main_inventory.write().unwrap();
        main.fill(ItemStack::new(64, &Item::STONE));
        main[0] = stack(63);
        drop(main);
        inv.set_stack_in_hand(pumpkin_util::Hand::Left, stack(63));
        assert!(give_inventory(&inv, &stack(3)).is_none());
        assert_eq!(inv.main_inventory.read().unwrap()[0].item_count, 63);
        assert_eq!(inv.off_hand_item().item_count, 63);
        assert!(give_inventory(&inv, &stack(2)).is_some());
        assert_eq!(inv.main_inventory.read().unwrap()[0].item_count, 64);
        assert_eq!(inv.off_hand_item().item_count, 64);
        assert!(give_inventory(&inv, &stack(1)).is_none());
    }

    #[test]
    fn atomic_give_uses_native_limits_and_occupied_slot_priority() {
        let inv = inventory();
        let pearl = |count| ItemStack::new(count, &Item::ENDER_PEARL);
        inv.main_inventory.write().unwrap()[0] = pearl(15);
        inv.main_inventory.write().unwrap()[5] = pearl(15);
        inv.set_stack_in_hand(pumpkin_util::Hand::Left, pearl(15));
        inv.set_selected_slot(5);
        assert_eq!(give_inventory(&inv, &pearl(1)).unwrap()[0].0, 5);
        assert_eq!(give_inventory(&inv, &pearl(1)).unwrap()[0].0, 40);
        let changed = give_inventory(&inv, &pearl(18)).unwrap();
        assert_eq!(changed.len(), 3);
        let main = inv.main_inventory.read().unwrap();
        assert_eq!(main[0].item_count, 16);
        assert_eq!(main[5].item_count, 16);
        assert_eq!(main[1].item_count, 16);
        assert_eq!(main[2].item_count, 1);
        assert_eq!(inv.off_hand_item().item_count, 16);
        drop(main);
        let busy = inv.main_inventory.write().unwrap();
        assert!(give_inventory(&inv, &pearl(1)).is_none());
        drop(busy);
        assert!(give_inventory(&inv, ItemStack::EMPTY).is_none());
    }

    #[test]
    fn atomic_give_preserves_components_and_does_not_fill_empty_offhand() {
        use pumpkin_data::data_component_impl::CustomDataImpl;
        use pumpkin_nbt::compound::NbtCompound;

        let marked = |count, marker| {
            let mut item = stack(count);
            let mut data = NbtCompound::new();
            data.put_int("Marker", marker);
            item.set_data_component(CustomDataImpl::new(data));
            item
        };
        let inv = inventory();
        let mut main = inv.main_inventory.write().unwrap();
        main.fill(ItemStack::new(64, &Item::STONE));
        main[0] = marked(63, 1);
        main[1] = marked(63, 2);
        drop(main);
        assert!(give_inventory(&inv, &marked(2, 1)).is_none());
        assert!(same(&inv.main_inventory.read().unwrap()[0], &marked(63, 1)));
        assert!(same(&inv.main_inventory.read().unwrap()[1], &marked(63, 2)));
        assert!(give_inventory(&inv, &marked(1, 1)).is_some());
        assert!(same(&inv.main_inventory.read().unwrap()[0], &marked(64, 1)));
        assert!(same(&inv.main_inventory.read().unwrap()[1], &marked(63, 2)));
        assert!(inv.off_hand_item().is_empty());
    }

    #[test]
    fn rejects_duplicate_invalid_and_oversize_slots() {
        let expected = saved(&stack(7));
        let oversized = saved(&stack(65));
        let mut edit = abi::PlayerSlotEdit {
            slot: 0,
            expected: Str::new(&expected),
            replacement: Str::EMPTY,
        };
        assert!(parse_edits(&[edit, edit], false).is_none());
        edit.slot = 36;
        assert!(parse_edits(&[edit], false).is_none());
        assert!(parse_edits(&[edit], true).is_some());
        edit.slot = 0;
        edit.replacement = Str::new(&oversized);
        assert!(parse_edits(&[edit], false).is_none());
        edit.replacement = Str::new(b"not nbt");
        assert!(parse_edits(&[edit], false).is_none());
    }

    #[test]
    fn batch_is_read_only_until_all_slots_match_and_locks_are_held() {
        let inv = inventory();
        inv.main_inventory.write().unwrap()[0] = stack(7);
        inv.set_stack_in_hand(pumpkin_util::Hand::Left, stack(5));
        let mut edits = [
            Edit {
                slot: 0,
                expected: stack(7),
                replacement: stack(2),
            },
            Edit {
                slot: 40,
                expected: stack(4),
                replacement: ItemStack::EMPTY.clone(),
            },
        ];
        assert!(prepare(&inv, &edits).is_none());
        assert_eq!(inv.main_inventory.read().unwrap()[0].item_count, 7);
        assert_eq!(inv.off_hand_item().item_count, 5);
        edits[1].expected = stack(5);
        let busy = inv.main_inventory.write().unwrap();
        assert!(prepare(&inv, &edits).is_none());
        drop(busy);
        let prepared = prepare(&inv, &edits).unwrap();
        assert!(inv.main_inventory.try_read().is_err());
        assert!(inv.entity_equipment.try_lock().is_err());
        prepared.commit(&edits);
        assert_eq!(inv.main_inventory.read().unwrap()[0].item_count, 2);
        assert!(inv.off_hand_item().is_empty());
    }

    #[test]
    fn equipped_compare_validates_preimage_and_armor_slot() {
        let inv = inventory();
        let chest = ItemStack::new(1, &Item::IRON_CHESTPLATE);
        inv.entity_equipment
            .lock()
            .unwrap()
            .put(&inv.equipment_slots[&38], chest.clone());
        let mut edits = [
            Edit {
                slot: 0,
                expected: ItemStack::EMPTY.clone(),
                replacement: stack(1),
            },
            Edit {
                slot: 38,
                expected: ItemStack::EMPTY.clone(),
                replacement: ItemStack::EMPTY.clone(),
            },
        ];
        assert!(prepare(&inv, &edits).is_none());
        edits[1].expected = chest.clone();
        edits[1].replacement = stack(1);
        assert!(prepare(&inv, &edits).is_none());
        assert!(inv.main_inventory.read().unwrap()[0].is_empty());
        edits[1].replacement = ItemStack::new(1, &Item::DIAMOND_CHESTPLATE);
        prepare(&inv, &edits).unwrap().commit(&edits);
        assert!(same(&inv.main_inventory.read().unwrap()[0], &stack(1)));
        assert!(same(
            &inv.entity_equipment
                .lock()
                .unwrap()
                .get(&inv.equipment_slots[&38]),
            &edits[1].replacement
        ));
    }
}
